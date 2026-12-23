-- What in an agent's work/ may hold outside content (A-01, D-8): written after
-- the conversation read some. `path` is relative to work/; '' = the whole folder,
-- when a process the app cannot follow file by file could write there.
CREATE TABLE work_taint (
  agent_id TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  PRIMARY KEY(agent_id, path)
) WITHOUT ROWID;
