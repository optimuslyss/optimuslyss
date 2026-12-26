-- M3: CLIs, teams and projects (docs/arquitetura/m3-plano.md §2).
CREATE TABLE cli_runtimes (
  provider_id TEXT PRIMARY KEY REFERENCES providers(id) ON DELETE CASCADE,
  exe_path TEXT NOT NULL, version TEXT, sha256 TEXT,
  integrity TEXT NOT NULL CHECK(integrity IN ('verified','unverifiable','mismatch','blocked_version')),
  auth_state TEXT NOT NULL CHECK(auth_state IN ('unknown','logged_in','logged_out')),
  terms_read_at TEXT,                  -- terms version the owner saw when connecting (HUB-03)
  checked_at TEXT NOT NULL
);
CREATE TABLE agent_projects (
  agent_id TEXT NOT NULL REFERENCES agents(id) ON DELETE CASCADE,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  PRIMARY KEY(agent_id, project_id)
) WITHOUT ROWID;
CREATE TABLE teams (
  id TEXT PRIMARY KEY, name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 60),
  project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
  coordinator_id TEXT NOT NULL REFERENCES agents(id),
  limits TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(limits)),
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE team_members (
  team_id TEXT NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
  agent_id TEXT NOT NULL REFERENCES agents(id),
  role TEXT CHECK(role IS NULL OR length(role) <= 60),
  PRIMARY KEY(team_id, agent_id)
) WITHOUT ROWID;
CREATE TABLE task_steps (
  id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, seq INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('model_turn','tool_call','delegation','approval','file_change','message')),
  agent_id TEXT, provider_id TEXT, model_id TEXT,
  summary TEXT NOT NULL CHECK(length(summary) <= 500),
  input_tokens INTEGER, output_tokens INTEGER, cost_musd INTEGER,
  status TEXT NOT NULL, started_at TEXT NOT NULL, finished_at TEXT,
  UNIQUE(task_id, seq)
);
CREATE TABLE timeline (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  at TEXT NOT NULL, kind TEXT NOT NULL, agent_id TEXT, ref_id TEXT NOT NULL,
  summary TEXT NOT NULL CHECK(length(summary) <= 500)
);
CREATE INDEX timeline_by_project ON timeline(project_id, at DESC);
CREATE INDEX tasks_by_root ON tasks(root_id);
