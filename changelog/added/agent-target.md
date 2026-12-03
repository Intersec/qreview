- **The agent works on the commit that you read** — the page tells the
  server which change and patch set it shows, and `qreview target` prints
  it. The agent reads that commit, not `HEAD`, which matters with
  `qreview <gerrit-url>`. It writes the findings of a review skill as
  remarks instead of changing the code.
