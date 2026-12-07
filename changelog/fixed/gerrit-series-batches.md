- A long series on a slow Gerrit lost its patch sets. qreview asked about
  every change in one query, which ran past the 5-second timeout, so every
  change read as never pushed: no change number, no For Gerrit box. qreview
  now splits the series into queries of 10 changes and runs 4 queries at a
  time, so it still asks about every change.
