DROP INDEX threads_by_workspace;
ALTER TABLE threads DROP COLUMN workspace_id;
DROP TABLE workspace_taint;
DROP TABLE workspaces;
ALTER TABLE projects DROP COLUMN trusted;
ALTER TABLE projects DROP COLUMN direct_agent_id;
ALTER TABLE agents DROP COLUMN kind;
