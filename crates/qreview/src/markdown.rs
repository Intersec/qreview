//! A Markdown file, rendered as HTML for the reader.
//!
//! Every tag of the output is written here, from a short list. HTML in the
//! source comes out as text, so a file of the repository can never put a tag
//! of its own on the page. See design section 3.8.
//!
//! Each leaf block carries `data-lines="12-18"`, the lines of the source it
//! came from. That is what lets the rendered pane follow the diff.
//!
//! The diff marks the blocks it touches. A block with added lines carries
//! `data-change`, and lines removed between two blocks become a marker that
//! carries `data-old`. The old text is never rendered.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::ops::Range;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};

use crate::model::{Hunk, RowKind, Span};

/// Above this size, a file has no rendered view.
pub const MAX_BYTES: usize = 1024 * 1024;

/// What the diff did to the new side of a file.
#[derive(Clone, Debug, Default)]
pub struct Changes {
    /// The lines of the new side that the diff adds.
    added: BTreeSet<usize>,
    removed: Vec<Removed>,
}

/// A run of lines that the diff removes.
#[derive(Clone, Debug)]
pub(crate) struct Removed {
    /// The line of the new side that the run follows. 0 is the top.
    pub(crate) after: usize,
    /// The first and the last line of the run, on the old side.
    pub(crate) old: (usize, usize),
}

impl Removed {
    /// The attributes of the marker of a run that no block owns.
    ///
    /// An empty mark in the margin: the pane is a document to read, and the
    /// diff beside it holds the lines.
    pub(crate) fn attrs(&self) -> String {
        let (first, last) = self.old;
        let words = match last - first + 1 {
            1 => "1 line removed".to_owned(),
            n => format!("{n} lines removed"),
        };
        format!("class=\"md-removed\" data-old=\"{first}-{last}\" title=\"{words}\"")
    }
}

impl Changes {
    pub fn of(hunks: &[Hunk]) -> Self {
        let mut changes = Self::default();

        for hunk in hunks {
            let mut last_new = hunk.new_start.saturating_sub(1);
            let mut run: Option<Removed> = None;

            for row in &hunk.rows {
                match (row.kind, row.old_line) {
                    (RowKind::Remove, Some(old)) => match run.as_mut() {
                        Some(open) => open.old.1 = old,
                        None => {
                            run = Some(Removed {
                                after: last_new,
                                old: (old, old),
                            })
                        }
                    },
                    _ => {
                        changes.removed.extend(run.take());
                        if let Some(new) = row.new_line {
                            if row.kind == RowKind::Add {
                                changes.added.insert(new);
                            }
                            last_new = new;
                        }
                    }
                }
            }
            changes.removed.extend(run);
        }
        changes
    }

    /// The changes of a test: the added lines, and each removed run as the
    /// line it follows and its old lines.
    #[cfg(test)]
    pub(crate) fn listed(added: &[usize], removed: &[(usize, usize, usize)]) -> Self {
        Self {
            added: added.iter().copied().collect(),
            removed: removed
                .iter()
                .map(|&(after, from, to)| Removed {
                    after,
                    old: (from, to),
                })
                .collect(),
        }
    }

    /// Whether a block owns a run: the block took the place of the run, or
    /// the run sat between two lines of the block.
    fn owns(&self, (first, last): (usize, usize), run: &Removed) -> bool {
        let next = run.after + 1;
        let replaced = first <= next && next <= last && self.added.contains(&next);
        let inside = first <= run.after && next <= last;
        replaced || inside
    }
}

/// What the diff did to one block: `add` or `modify`, and the old lines it
/// owns.
pub(crate) type Mark = (&'static str, Option<(usize, usize)>);

/// What the second pass writes on each block, from the blocks that the
/// first pass found.
#[derive(Default)]
pub(crate) struct Plan {
    /// By the lines of a block.
    pub(crate) marks: HashMap<(usize, usize), Mark>,
    /// The runs that no block owns, in the order of the file.
    pub(crate) loose: Vec<Removed>,
}

impl Plan {
    pub(crate) fn new(changes: &Changes, leaves: &[(usize, usize)]) -> Self {
        let mut plan = Self::default();

        for run in &changes.removed {
            if !leaves.iter().any(|leaf| changes.owns(*leaf, run)) {
                plan.loose.push(run.clone());
            }
        }
        for &(first, last) in leaves {
            let owned: Vec<&Removed> = changes
                .removed
                .iter()
                .filter(|run| changes.owns((first, last), run))
                .collect();
            let added = changes.added.range(first..=last).count();
            let kind = match (added, owned.is_empty()) {
                (0, true) => continue,
                (n, true) if n == last - first + 1 => "add",
                _ => "modify",
            };
            let old = owned
                .iter()
                .map(|run| run.old)
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
            plan.marks.insert((first, last), (kind, old));
        }
        plan
    }
}

/// Render a Markdown text, with the marks of what the diff changed.
///
/// `dir` is the directory of the file in the tree, which a relative image
/// is read from. `paint` colors a fenced block: it takes the language of the
/// fence and the code, and answers the spans of each line, in bytes.
pub fn render(
    text: &str,
    dir: &str,
    changes: &Changes,
    paint: &dyn Fn(&str, &str) -> Vec<Vec<Span>>,
) -> String {
    // Whether a run is a marker depends on blocks that come after it, so a
    // first pass finds the blocks. It colors nothing.
    let leaves = Writer::run(text, dir, &Plan::default(), &|_, _| Vec::new()).leaves;
    let plan = Plan::new(changes, &leaves);

    Writer::run(text, dir, &plan, paint).out.concat()
}

/// What kind of block is open, which says what a marker may be written as.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    /// An item of a tight list, or a definition: text may sit in it with
    /// no paragraph.
    Bare,
    List,
    Table,
    Other,
}

struct Writer<'p> {
    /// Pieces rather than one string, so the opening tag of a run can be
    /// written once its last line is known.
    out: Vec<String>,
    plan: &'p Plan,
    /// The runs of `plan.loose` not written yet.
    loose: VecDeque<Removed>,
    /// The lines of every leaf block, in order.
    leaves: Vec<(usize, usize)>,
    /// The byte where each line starts.
    starts: Vec<usize>,
    /// Text directly in a list item, which has no paragraph of its own: the
    /// piece that holds its opening tag, and the bytes it covers so far.
    run: Option<(usize, Range<usize>)>,
    blocks: Vec<Open>,
    /// For each open link, whether it was written as an `<a>`.
    links: Vec<bool>,
    aligns: Vec<Alignment>,
    cell: usize,
    head: bool,
    /// A fenced or indented block being read: its language, its code, and
    /// its lines.
    code: Option<(String, String, String)>,
    /// An image of the tree being read: its path, its alternative text and
    /// its title. The text arrives as events, and an `alt` needs all of it.
    image: Option<(String, String, String)>,
    dir: &'p str,
    paint: &'p dyn Fn(&str, &str) -> Vec<Vec<Span>>,
}

impl<'p> Writer<'p> {
    fn run(
        text: &str,
        dir: &'p str,
        plan: &'p Plan,
        paint: &'p dyn Fn(&str, &str) -> Vec<Vec<Span>>,
    ) -> Self {
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_GFM;
        let mut writer = Writer {
            out: Vec::new(),
            plan,
            loose: plan.loose.iter().cloned().collect(),
            leaves: Vec::new(),
            starts: line_starts(text),
            run: None,
            blocks: Vec::new(),
            links: Vec::new(),
            aligns: Vec::new(),
            cell: 0,
            head: false,
            code: None,
            image: None,
            dir,
            paint,
        };

        for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
            writer.event(event, range);
        }
        writer.close_run();
        writer.markers(usize::MAX);
        writer
    }

    fn event(&mut self, event: Event, range: Range<usize>) {
        if let Some((_, code, _)) = self.code.as_mut() {
            match event {
                Event::Text(text) => code.push_str(&text),
                Event::End(TagEnd::CodeBlock) => self.code_block(),
                _ => {}
            }
            return;
        }
        if let Some((_, alt, _)) = self.image.as_mut() {
            match event {
                Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                Event::End(TagEnd::Image) => self.close_image(&range),
                _ => {}
            }
            return;
        }

        match event {
            Event::Start(tag) => self.start(tag, range),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.inline(&range, escape(&text)),
            Event::Code(text) => self.inline(&range, format!("<code>{}</code>", escape(&text))),
            Event::Html(text) | Event::InlineHtml(text) => self.inline(&range, escape(&text)),
            Event::InlineMath(text) | Event::DisplayMath(text) => {
                self.inline(&range, format!("<code>{}</code>", escape(&text)))
            }
            Event::FootnoteReference(label) => {
                self.inline(&range, format!("<sup>[{}]</sup>", escape(&label)))
            }
            Event::SoftBreak => self.inline(&range, "\n".to_owned()),
            Event::HardBreak => self.inline(&range, "<br>".to_owned()),
            Event::TaskListMarker(done) => {
                let mark = if done { "☑" } else { "☐" };
                self.inline(&range, format!("<span class=\"md-task\">{mark}</span> "))
            }
            Event::Rule => {
                self.close_run();
                self.markers(self.line_of(range.start));
                let lines = self.lines(&range);
                self.push(format!("<hr {lines}>"));
            }
        }
    }

    fn start(&mut self, tag: Tag, range: Range<usize>) {
        // Inline tags open inside a block. Every other tag closes the text
        // that sat directly in a list item.
        let inline = matches!(
            tag,
            Tag::Emphasis
                | Tag::Strong
                | Tag::Strikethrough
                | Tag::Superscript
                | Tag::Subscript
                | Tag::Link { .. }
                | Tag::Image { .. }
        );
        if !inline {
            self.close_run();
            self.markers(self.line_of(range.start));
            let open = match tag {
                Tag::Item | Tag::DefinitionListDefinition => Open::Bare,
                Tag::List(_) => Open::List,
                Tag::Table(_) => Open::Table,
                _ => Open::Other,
            };
            if !matches!(tag, Tag::CodeBlock(_)) {
                self.blocks.push(open);
            }
        }
        // Only a leaf block carries lines: a list or a table holds none of
        // its own, and counting one would make it own what its rows own.
        let html = match tag {
            Tag::Paragraph => format!("<p {}>", self.lines(&range)),
            Tag::Heading { level, .. } => format!("<{} {}>", heading(level), self.lines(&range)),
            Tag::BlockQuote(kind) => match kind.map(alert) {
                Some(name) => format!("<blockquote class=\"md-alert md-alert-{name}\">"),
                None => "<blockquote>".to_owned(),
            },
            Tag::CodeBlock(kind) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                let lines = self.lines(&range);
                self.code = Some((language, String::new(), lines));
                return;
            }
            Tag::HtmlBlock => format!("<pre class=\"md-html\" {}>", self.lines(&range)),
            Tag::List(Some(first)) => format!("<ol start=\"{first}\">"),
            Tag::List(None) => "<ul>".to_owned(),
            Tag::Item => "<li>".to_owned(),
            Tag::FootnoteDefinition(label) => {
                format!("<div class=\"md-footnote\"><sup>[{}]</sup>", escape(&label))
            }
            Tag::DefinitionList => "<dl>".to_owned(),
            Tag::DefinitionListTitle => format!("<dt {}>", self.lines(&range)),
            Tag::DefinitionListDefinition => "<dd>".to_owned(),
            Tag::Table(aligns) => {
                self.aligns = aligns;
                "<table>".to_owned()
            }
            Tag::TableHead => {
                self.head = true;
                self.cell = 0;
                format!("<thead><tr {}>", self.lines(&range))
            }
            Tag::TableRow => {
                self.cell = 0;
                format!("<tr {}>", self.lines(&range))
            }
            Tag::TableCell => {
                let name = if self.head { "th" } else { "td" };
                let align = match self.aligns.get(self.cell) {
                    Some(Alignment::Left) => " class=\"md-left\"",
                    Some(Alignment::Center) => " class=\"md-center\"",
                    Some(Alignment::Right) => " class=\"md-right\"",
                    _ => "",
                };
                self.cell += 1;
                format!("<{name}{align}>")
            }
            Tag::Emphasis => "<em>".to_owned(),
            Tag::Strong => "<strong>".to_owned(),
            Tag::Strikethrough => "<del>".to_owned(),
            Tag::Superscript => "<sup>".to_owned(),
            Tag::Subscript => "<sub>".to_owned(),
            Tag::Link { dest_url, .. } => {
                let open = opens(&dest_url);
                self.links.push(open);
                match open {
                    true => format!(
                        "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">",
                        escape(&dest_url)
                    ),
                    // The target may not be part of the change, and an
                    // anchor would move the page rather than the document.
                    false => format!("<span class=\"md-link\" title=\"{}\">", escape(&dest_url)),
                }
            }
            // An image of the tree is read from the object database. One on
            // another host is a link: opening a review reaches no network.
            Tag::Image {
                dest_url, title, ..
            } => {
                if let Some(path) = resolve(self.dir, &dest_url) {
                    self.image = Some((path, String::new(), title.to_string()));
                    return;
                }
                let open = opens(&dest_url);
                self.links.push(open);
                match open {
                    true => format!(
                        "<a class=\"md-image\" href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">",
                        escape(&dest_url)
                    ),
                    false => {
                        format!("<span class=\"md-image\" title=\"{}\">", escape(&dest_url))
                    }
                }
            }
            Tag::MetadataBlock(_) => String::new(),
        };
        match inline {
            true => self.inline(&range, html),
            false => self.push(html),
        }
    }

    fn end(&mut self, tag: TagEnd) {
        let inline = matches!(
            tag,
            TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Superscript
                | TagEnd::Subscript
                | TagEnd::Link
                | TagEnd::Image
        );
        if !inline {
            self.close_run();
            self.blocks.pop();
        }
        let html = match tag {
            TagEnd::Paragraph => "</p>",
            TagEnd::Heading(level) => {
                self.push(format!("</{}>", heading(level)));
                return;
            }
            TagEnd::BlockQuote(_) => "</blockquote>",
            TagEnd::CodeBlock => "",
            TagEnd::HtmlBlock => "</pre>",
            TagEnd::List(true) => "</ol>",
            TagEnd::List(false) => "</ul>",
            TagEnd::Item => "</li>",
            TagEnd::FootnoteDefinition => "</div>",
            TagEnd::DefinitionList => "</dl>",
            TagEnd::DefinitionListTitle => "</dt>",
            TagEnd::DefinitionListDefinition => "</dd>",
            TagEnd::Table => "</tbody></table>",
            TagEnd::TableHead => {
                self.head = false;
                "</tr></thead><tbody>"
            }
            TagEnd::TableRow => "</tr>",
            TagEnd::TableCell => match self.head {
                true => "</th>",
                false => "</td>",
            },
            TagEnd::Emphasis => "</em>",
            TagEnd::Strong => "</strong>",
            TagEnd::Strikethrough => "</del>",
            TagEnd::Superscript => "</sup>",
            TagEnd::Subscript => "</sub>",
            TagEnd::Link | TagEnd::Image => match self.links.pop() {
                Some(true) => "</a>",
                _ => "</span>",
            },
            TagEnd::MetadataBlock(_) => "",
        };
        self.push(html.to_owned());
    }

    /// Write inline content, and open a run when it sits directly in an
    /// item: a tight list has no paragraph to carry the lines.
    fn inline(&mut self, range: &Range<usize>, html: String) {
        if self.in_bare_item() {
            match self.run.as_mut() {
                Some((_, covered)) => covered.end = covered.end.max(range.end),
                None => {
                    self.markers(self.line_of(range.start));
                    self.out.push(String::new());
                    self.run = Some((self.out.len() - 1, range.clone()));
                }
            }
        }
        self.push(html);
    }

    /// The last open block is an item or a definition, with no paragraph.
    fn in_bare_item(&self) -> bool {
        self.blocks.last() == Some(&Open::Bare)
    }

    /// Write a marker for each loose run that sits before line `line`.
    ///
    /// A marker stands where a block could: an item in a list, a row in a
    /// table, and a division anywhere else.
    fn markers(&mut self, line: usize) {
        while self.loose.front().is_some_and(|run| run.after < line) {
            let Some(run) = self.loose.pop_front() else {
                break;
            };
            let attrs = run.attrs();
            let html = match self.blocks.last() {
                Some(Open::List) => format!("<li {attrs}></li>"),
                Some(Open::Table) => format!(
                    "<tr {attrs}><td colspan=\"{}\"></td></tr>",
                    self.aligns.len().max(1)
                ),
                _ => format!("<div {attrs}></div>"),
            };
            self.push(html);
        }
    }

    fn close_run(&mut self) {
        if let Some((piece, covered)) = self.run.take() {
            let lines = self.lines(&covered);
            self.out[piece] = format!("<div class=\"md-line\" {lines}>");
            self.push("</div>".to_owned());
        }
    }

    fn close_image(&mut self, range: &Range<usize>) {
        let Some((path, alt, title)) = self.image.take() else {
            return;
        };
        // The page turns the path into an address of the blob route: only
        // it knows the change and the version being read.
        let mut html = format!(
            "<img class=\"md-img\" data-path=\"{}\" alt=\"{}\" loading=\"lazy\"",
            escape(&path),
            escape(&alt)
        );
        if !title.is_empty() {
            html.push_str(&format!(" title=\"{}\"", escape(&title)));
        }
        html.push('>');
        self.inline(range, html);
    }

    fn code_block(&mut self) {
        let Some((language, code, lines)) = self.code.take() else {
            return;
        };
        // The page draws a diagram in place of its code. See `mermaid.ts`.
        let diagram = language == "mermaid";
        let spans = match language.is_empty() || diagram {
            true => Vec::new(),
            false => (self.paint)(&language, &code),
        };

        let class = if diagram {
            "md-code md-mermaid"
        } else {
            "md-code"
        };
        let mut html = format!("<pre class=\"{class}\" {lines}><code>");
        for (number, line) in code.lines().enumerate() {
            if number > 0 {
                html.push('\n');
            }
            html.push_str(&painted(line, spans.get(number).map_or(&[], Vec::as_slice)));
        }
        html.push_str("</code></pre>");
        self.push(html);
    }

    fn push(&mut self, html: String) {
        self.out.push(html);
    }

    /// The attributes of a leaf block over a range of bytes: its lines,
    /// which count from 1, and what the diff did to it.
    fn lines(&mut self, range: &Range<usize>) -> String {
        let first = self.line_of(range.start);
        let last = self.line_of(range.end.saturating_sub(1).max(range.start));
        self.leaves.push((first, last));

        let mut attrs = format!("data-lines=\"{first}-{last}\"");
        if let Some((kind, old)) = self.plan.marks.get(&(first, last)) {
            attrs.push_str(&format!(" data-change=\"{kind}\""));
            if let Some((from, to)) = old {
                attrs.push_str(&format!(" data-old=\"{from}-{to}\""));
            }
        }
        attrs
    }

    fn line_of(&self, byte: usize) -> usize {
        self.starts.partition_point(|start| *start <= byte)
    }
}

fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect()
}

/// One line of code, with its syntax classes.
pub(crate) fn painted(line: &str, spans: &[Span]) -> String {
    let mut html = String::new();
    let mut last = 0;

    for span in spans {
        let (Some(before), Some(inside)) =
            (line.get(last..span.start), line.get(span.start..span.end))
        else {
            continue;
        };
        html.push_str(&escape(before));
        html.push_str(&format!(
            "<span class=\"{}\">{}</span>",
            escape(&span.cls),
            escape(inside)
        ));
        last = span.end;
    }
    html.push_str(&escape(line.get(last..).unwrap_or_default()));
    html
}

/// The path in the tree of an image that a file in `dir` names, or `None`
/// when the image is not in the tree: on another host, in a `data:` address,
/// or above the top of the tree.
pub(crate) fn resolve(dir: &str, dest: &str) -> Option<String> {
    let dest = dest.split(['#', '?']).next()?;
    // A scheme is a word and a colon before any slash: `https:`, `data:`.
    let scheme = dest
        .find(':')
        .is_some_and(|colon| !dest[..colon].contains('/'));
    if dest.is_empty() || scheme || dest.starts_with("//") {
        return None;
    }
    let dest = unescape(dest);
    // A leading slash names the top of the tree, the way a forge reads it.
    let (base, rest) = match dest.strip_prefix('/') {
        Some(rest) => ("", rest),
        None => (dir, dest.as_str()),
    };

    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Undo the percent escapes of an address: `my%20figure.png`.
fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[at], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Only a link that leaves the page for another host opens.
pub(crate) fn opens(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

fn heading(level: HeadingLevel) -> &'static str {
    match level {
        HeadingLevel::H1 => "h1",
        HeadingLevel::H2 => "h2",
        HeadingLevel::H3 => "h3",
        HeadingLevel::H4 => "h4",
        HeadingLevel::H5 => "h5",
        HeadingLevel::H6 => "h6",
    }
}

fn alert(kind: BlockQuoteKind) -> &'static str {
    match kind {
        BlockQuoteKind::Note => "note",
        BlockQuoteKind::Tip => "tip",
        BlockQuoteKind::Important => "important",
        BlockQuoteKind::Warning => "warning",
        BlockQuoteKind::Caution => "caution",
    }
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> String {
        render(text, "docs", &Changes::default(), &|_, _| Vec::new())
    }

    #[test]
    fn each_block_carries_its_lines() {
        let html = plain("# Title\n\nOne line,\nand a second.\n\n---\n");

        assert_eq!(
            html,
            "<h1 data-lines=\"1-1\">Title</h1>\
             <p data-lines=\"3-4\">One line,\nand a second.</p>\
             <hr data-lines=\"6-6\">"
        );
    }

    #[test]
    fn a_tight_item_carries_its_own_lines_not_those_of_its_children() {
        let html = plain("- one\n  - two\n- three\n");

        assert_eq!(
            html,
            "<ul><li><div class=\"md-line\" data-lines=\"1-1\">one</div>\
             <ul><li><div class=\"md-line\" data-lines=\"2-2\">two</div></li></ul></li>\
             <li><div class=\"md-line\" data-lines=\"3-3\">three</div></li></ul>"
        );
    }

    #[test]
    fn a_loose_item_leaves_the_lines_to_its_paragraphs() {
        let html = plain("1. one\n\n2. two\n");

        assert_eq!(
            html,
            "<ol start=\"1\"><li><p data-lines=\"1-1\">one</p></li>\
             <li><p data-lines=\"3-3\">two</p></li></ol>"
        );
    }

    #[test]
    fn a_table_row_carries_its_lines() {
        let html = plain("| a | b |\n|:--|--:|\n| 1 | 2 |\n");

        assert_eq!(
            html,
            "<table><thead><tr data-lines=\"1-1\">\
             <th class=\"md-left\">a</th><th class=\"md-right\">b</th></tr></thead>\
             <tbody><tr data-lines=\"3-3\">\
             <td class=\"md-left\">1</td><td class=\"md-right\">2</td></tr></tbody></table>"
        );
    }

    #[test]
    fn raw_html_is_shown_as_text() {
        let html = plain("<script>alert(1)</script>\n\nA <b>bold</b> word.\n");

        assert!(!html.contains("<script"), "{html}");
        assert!(!html.contains("<b>"), "{html}");
        assert!(html.contains("&lt;script&gt;"), "{html}");
        assert!(html.contains("A &lt;b&gt;bold&lt;/b&gt; word."), "{html}");
    }

    #[test]
    fn only_a_link_to_another_host_opens() {
        let html = plain("[web](https://example.com) [bad](javascript:alert(1)) [doc](other.md)\n");

        assert!(html.contains(
            "<a href=\"https://example.com\" target=\"_blank\" rel=\"noopener noreferrer\">web</a>"
        ));
        assert!(!html.contains("href=\"javascript"), "{html}");
        assert!(html.contains("<span class=\"md-link\" title=\"other.md\">doc</span>"));
    }

    #[test]
    fn an_image_of_the_tree_names_its_path() {
        let html = plain("![a `big` diagram](img/a.png \"The flow\")\n");

        assert_eq!(
            html,
            "<p data-lines=\"1-1\"><img class=\"md-img\" data-path=\"docs/img/a.png\" \
             alt=\"a big diagram\" loading=\"lazy\" title=\"The flow\"></p>"
        );
    }

    #[test]
    fn an_image_on_another_host_is_a_link_and_is_never_fetched() {
        let html = plain("![logo](https://example.com/logo.png) ![x](data:image/png;base64,AA)\n");

        assert!(!html.contains("<img"), "{html}");
        assert!(html.contains(
            "<a class=\"md-image\" href=\"https://example.com/logo.png\" target=\"_blank\" \
             rel=\"noopener noreferrer\">logo</a>"
        ));
        assert!(
            html.contains("<span class=\"md-image\" title=\"data:image/png;base64,AA\">x</span>")
        );
    }

    #[test]
    fn a_path_is_resolved_against_the_directory_of_the_file() {
        assert_eq!(resolve("docs", "a.png").as_deref(), Some("docs/a.png"));
        assert_eq!(
            resolve("docs/guide", "../img/a.png").as_deref(),
            Some("docs/img/a.png")
        );
        assert_eq!(
            resolve("docs", "./a.png#top").as_deref(),
            Some("docs/a.png")
        );
        assert_eq!(resolve("docs", "/img/a.png").as_deref(), Some("img/a.png"));
        assert_eq!(
            resolve("docs", "my%20figure.png").as_deref(),
            Some("docs/my figure.png")
        );
        assert_eq!(resolve("", "a.png").as_deref(), Some("a.png"));
    }

    #[test]
    fn a_path_outside_the_tree_is_not_an_image_of_it() {
        assert_eq!(resolve("docs", "../../a.png"), None);
        assert_eq!(resolve("docs", "https://example.com/a.png"), None);
        assert_eq!(resolve("docs", "//example.com/a.png"), None);
        assert_eq!(resolve("docs", "data:image/png;base64,AA"), None);
        assert_eq!(resolve("docs", ""), None);
    }

    #[test]
    fn a_fenced_block_is_painted_in_the_language_of_its_fence() {
        let paint = |language: &str, code: &str| {
            assert_eq!(language, "c");
            assert_eq!(code, "int a;\nint <b>;\n");
            vec![
                vec![Span {
                    start: 0,
                    end: 3,
                    cls: "tok-storage".to_owned(),
                }],
                Vec::new(),
            ]
        };
        let html = render(
            "Text.\n\n```c\nint a;\nint <b>;\n```\n",
            "",
            &Changes::default(),
            &paint,
        );

        assert!(html.ends_with(
            "<pre class=\"md-code\" data-lines=\"3-6\"><code>\
             <span class=\"tok-storage\">int</span> a;\nint &lt;b&gt;;</code></pre>"
        ));
    }

    #[test]
    fn a_mermaid_block_is_left_for_the_page_to_draw() {
        let paint = |_: &str, _: &str| -> Vec<Vec<Span>> { panic!("a diagram is not painted") };
        let html = render(
            "```mermaid\ngraph LR\n  A --> B\n```\n",
            "",
            &Changes::default(),
            &paint,
        );

        assert_eq!(
            html,
            "<pre class=\"md-code md-mermaid\" data-lines=\"1-4\"><code>graph LR\n  A --&gt; B</code></pre>"
        );
    }

    #[test]
    fn a_task_and_an_alert_render() {
        let html = plain("- [x] done\n\n> [!WARNING]\n> Careful.\n");

        assert!(
            html.contains("<span class=\"md-task\">☑</span> done"),
            "{html}"
        );
        assert!(
            html.contains(
                "<blockquote class=\"md-alert md-alert-warning\"><p data-lines=\"4-4\">Careful.</p>"
            ),
            "{html}"
        );
    }

    fn changes(added: &[usize], removed: &[(usize, usize, usize)]) -> Changes {
        Changes::listed(added, removed)
    }

    fn marked(text: &str, changes: &Changes) -> String {
        render(text, "", changes, &|_, _| Vec::new())
    }

    #[test]
    fn a_block_of_added_lines_is_added_and_one_with_some_is_modified() {
        let html = marked("# Title\n\nOne,\ntwo.\n", &changes(&[1, 4], &[]));

        assert_eq!(
            html,
            "<h1 data-lines=\"1-1\" data-change=\"add\">Title</h1>\
             <p data-lines=\"3-4\" data-change=\"modify\">One,\ntwo.</p>"
        );
    }

    #[test]
    fn a_block_that_replaces_lines_owns_them_and_no_marker_shows() {
        // Line 3 was rewritten: git removes the old one, then adds the new.
        let html = marked("# Title\n\nOne,\ntwo.\n", &changes(&[3], &[(2, 3, 3)]));

        assert_eq!(
            html,
            "<h1 data-lines=\"1-1\">Title</h1>\
             <p data-lines=\"3-4\" data-change=\"modify\" data-old=\"3-3\">One,\ntwo.</p>"
        );
    }

    #[test]
    fn lines_lost_inside_a_block_modify_it() {
        let html = marked("One,\ntwo.\n", &changes(&[], &[(1, 2, 3)]));

        assert_eq!(
            html,
            "<p data-lines=\"1-2\" data-change=\"modify\" data-old=\"2-3\">One,\ntwo.</p>"
        );
    }

    #[test]
    fn lines_removed_between_two_blocks_leave_a_marker() {
        let html = marked("One.\n\nTwo.\n", &changes(&[], &[(2, 3, 5)]));

        assert_eq!(
            html,
            "<p data-lines=\"1-1\">One.</p>\
             <div class=\"md-removed\" data-old=\"3-5\" title=\"3 lines removed\"></div>\
             <p data-lines=\"3-3\">Two.</p>"
        );
    }

    #[test]
    fn a_marker_is_an_item_in_a_list_and_a_row_in_a_table() {
        let list = marked("- one\n- two\n", &changes(&[], &[(1, 2, 2)]));
        assert_eq!(
            list,
            "<ul><li><div class=\"md-line\" data-lines=\"1-1\">one</div></li>\
             <li class=\"md-removed\" data-old=\"2-2\" title=\"1 line removed\"></li>\
             <li><div class=\"md-line\" data-lines=\"2-2\">two</div></li></ul>"
        );

        let table = marked(
            "| a | b |\n|---|---|\n| 1 | 2 |\n",
            &changes(&[], &[(2, 3, 3)]),
        );
        assert!(
            table.contains(
                "<tbody><tr class=\"md-removed\" data-old=\"3-3\" title=\"1 line removed\">\
                 <td colspan=\"2\"></td></tr><tr data-lines=\"3-3\">"
            ),
            "{table}"
        );
    }

    #[test]
    fn lines_removed_at_the_end_leave_a_marker_at_the_end() {
        let html = marked("One.\n", &changes(&[], &[(1, 2, 2)]));

        assert!(
            html.ends_with(
                "<div class=\"md-removed\" data-old=\"2-2\" title=\"1 line removed\"></div>"
            ),
            "{html}"
        );
    }

    #[test]
    fn the_changes_are_read_from_the_hunks() {
        use crate::model::Row;

        let row = |kind, old_line, new_line| Row {
            kind,
            old_line,
            new_line,
            text: String::new(),
            no_newline: false,
            tokens: Vec::new(),
            words: Vec::new(),
            rebase: false,
            trailing: None,
        };
        let hunk = Hunk {
            old_start: 1,
            old_lines: 4,
            new_start: 1,
            new_lines: 3,
            header: String::new(),
            rows: vec![
                row(RowKind::Context, Some(1), Some(1)),
                row(RowKind::Remove, Some(2), None),
                row(RowKind::Remove, Some(3), None),
                row(RowKind::Add, None, Some(2)),
                row(RowKind::Context, Some(4), Some(3)),
            ],
        };

        let read = Changes::of(&[hunk]);

        assert_eq!(read.added.iter().copied().collect::<Vec<_>>(), [2]);
        assert_eq!(read.removed.len(), 1);
        assert_eq!(read.removed[0].after, 1);
        assert_eq!(read.removed[0].old, (2, 3));
    }
}
