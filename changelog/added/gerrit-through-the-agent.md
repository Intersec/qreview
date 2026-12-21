- **Gerrit through the agent** — without `gerrit.auth.command`, Send hands
  the remarks to the agent that listens. The agent creates the drafts with
  its own Gerrit tools, such as a Gerrit MCP server, and reports each one
  with `qreview sent`. Until it does, the top bar shows them as **Agent
  sending**, and Send leaves them out. Click **Agent sending** to hand them
  again. `qreview feed` shows the threads that the agent read, such as those
  of a private change. Credentials that Gerrit accepts still win.
