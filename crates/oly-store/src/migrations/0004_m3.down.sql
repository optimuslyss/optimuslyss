-- Reverts 0004_m3. Development and tests only (see 0002_m2.down.sql).
DROP INDEX tasks_by_root;
DROP TABLE timeline;
DROP TABLE task_steps;
DROP TABLE team_members;
DROP TABLE teams;
DROP TABLE agent_projects;
DROP TABLE cli_runtimes;
