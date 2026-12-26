-- Sessions with a folder of their own (docs/design/m3-interface-projetos-e-bots.md §6).
-- A folder a project's sessions work in: the project's own (`root`), or a light
-- clone with its own branch (`worktree`).
CREATE TABLE workspaces (
  id TEXT PRIMARY KEY,                 -- wsp_...
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK(kind IN ('root','worktree')),
  path TEXT NOT NULL,                  -- canonical
  branch TEXT,                         -- worktree only
  base_ref TEXT, base_sha TEXT,        -- what the branch started from
  published_sha TEXT,                  -- where the app left the branch in the project's repository
  pr_number INTEGER, pr_url TEXT,
  created_at TEXT NOT NULL, removed_at TEXT,
  CHECK((kind = 'worktree') = (branch IS NOT NULL AND base_sha IS NOT NULL))
);
CREATE UNIQUE INDEX workspaces_live_path ON workspaces(path) WHERE removed_at IS NULL;
CREATE INDEX workspaces_by_project ON workspaces(project_id);

-- NULL: a conversation outside any project folder, as before. Never changes.
ALTER TABLE threads ADD COLUMN workspace_id TEXT REFERENCES workspaces(id);
CREATE INDEX threads_by_workspace ON threads(workspace_id) WHERE workspace_id IS NOT NULL;

-- `direct`: answers for a project's sessions that use a model with no bot. One
-- per project, out of every list: tasks, approvals, usage and audit point to an agent.
ALTER TABLE agents ADD COLUMN kind TEXT NOT NULL DEFAULT 'bot' CHECK(kind IN ('bot','direct'));
ALTER TABLE projects ADD COLUMN direct_agent_id TEXT REFERENCES agents(id);
-- "Confio neste projeto": what its folder holds counts as clean content.
ALTER TABLE projects ADD COLUMN trusted INTEGER NOT NULL DEFAULT 0 CHECK(trusted IN (0, 1));

-- As `work_taint`, for a project session's folder: what a conversation that read
-- outside content wrote there. Counts in a trusted project; trusting it again clears it.
CREATE TABLE workspace_taint (
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  PRIMARY KEY(workspace_id, path)
) WITHOUT ROWID;
