//! `projects`, `agent_projects`, `teams`, `team_members` and `timeline`
//! (M3: PRJ-01 to PRJ-04, HUB-06; m3-plano §9).

use rusqlite::{Connection, OptionalExtension, Row, params};

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectRow {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// Canonical folder.
    pub root_path: String,
    pub created_at: String,
    pub archived_at: Option<String>,
}

/// What waits for the owner and who works, per project (PRJ-02 overview).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectCounts {
    pub agents: u32,
    pub active_tasks: u32,
    pub pending_approvals: u32,
    pub failed_tasks: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TeamRow {
    pub id: String,
    pub project_id: Option<String>,
    pub name: String,
    pub coordinator_id: String,
    /// `(agent_id, role)`, by agent id.
    pub members: Vec<(String, Option<String>)>,
    pub limits: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimelineRow {
    pub id: String,
    pub project_id: String,
    pub at: String,
    /// `task.started`, `task.done`, `task.failed`, `delegation`, `report`...
    pub kind: String,
    pub agent_id: Option<String>,
    /// Task (or approval) the entry is about.
    pub ref_id: String,
    pub summary: String,
}

const PROJECT: &str =
    "SELECT id, name, description, root_path, created_at, archived_at FROM projects";

fn project(r: &Row) -> rusqlite::Result<ProjectRow> {
    Ok(ProjectRow {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        root_path: r.get(3)?,
        created_at: r.get(4)?,
        archived_at: r.get(5)?,
    })
}

pub fn create(
    conn: &Connection,
    id: &str,
    name: &str,
    description: Option<&str>,
    root_path: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        concat!(
            "INSERT INTO projects (id, name, description, root_path, created_at) VALUES (?1, ?2, ?3, ?4, ",
            now!(),
            ")"
        ),
        params![id, name, description, root_path],
    )?;
    Ok(())
}

pub fn update(
    conn: &Connection,
    id: &str,
    name: &str,
    description: Option<&str>,
) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE projects SET name = ?2, description = ?3 WHERE id = ?1",
        params![id, name, description],
    )? == 1)
}

/// Archives or restores; nothing is deleted.
pub fn set_archived(conn: &Connection, id: &str, archived: bool) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        concat!(
            "UPDATE projects SET archived_at = CASE WHEN ?2 THEN COALESCE(archived_at, ",
            now!(),
            ") END WHERE id = ?1"
        ),
        params![id, archived],
    )? == 1)
}

pub fn get(conn: &Connection, id: &str) -> rusqlite::Result<Option<ProjectRow>> {
    conn.query_row(&format!("{PROJECT} WHERE id = ?1"), [id], project)
        .optional()
}

/// Active first, then by name.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<ProjectRow>> {
    let mut st = conn.prepare(&format!(
        "{PROJECT} ORDER BY archived_at IS NOT NULL, name COLLATE NOCASE"
    ))?;
    st.query_map([], project)?.collect()
}

pub fn counts(conn: &Connection, id: &str) -> rusqlite::Result<ProjectCounts> {
    conn.query_row(
        "SELECT
            (SELECT COUNT(*) FROM agent_projects WHERE project_id = ?1),
            (SELECT COUNT(*) FROM tasks WHERE project_id = ?1
               AND status IN ('queued','running','waiting_approval','waiting_slot','waiting_quota')),
            (SELECT COUNT(*) FROM approvals a JOIN tasks k ON k.id = a.task_id
               WHERE k.project_id = ?1 AND a.status = 'pending'),
            (SELECT COUNT(*) FROM tasks WHERE project_id = ?1 AND status = 'failed'
               AND finished_at > strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-1 day'))",
        [id],
        |r| {
            Ok(ProjectCounts {
                agents: r.get(0)?,
                active_tasks: r.get(1)?,
                pending_approvals: r.get(2)?,
                failed_tasks: r.get(3)?,
            })
        },
    )
}

pub fn agents_of(conn: &Connection, project_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut st = conn.prepare(
        "SELECT ap.agent_id FROM agent_projects ap JOIN agents a ON a.id = ap.agent_id
         WHERE ap.project_id = ?1 ORDER BY a.name COLLATE NOCASE",
    )?;
    st.query_map([project_id], |r| r.get(0))?.collect()
}

/// Replaces the bots the owner authorised in a project (design
/// `m3-interface-projetos-e-bots.md` §6.1): only the authorisation, no folder
/// grant; the session's folder comes from the session. Returns the agents added.
pub fn set_agents(
    conn: &Connection,
    project_id: &str,
    agent_ids: &[String],
) -> rusqlite::Result<Vec<String>> {
    let before = agents_of(conn, project_id)?;
    for gone in before.iter().filter(|a| !agent_ids.contains(a)) {
        conn.execute(
            "DELETE FROM agent_projects WHERE project_id = ?1 AND agent_id = ?2",
            params![project_id, gone],
        )?;
    }
    let mut added = Vec::new();
    for a in agent_ids.iter().filter(|a| !before.contains(a)) {
        conn.execute(
            "INSERT INTO agent_projects (agent_id, project_id) VALUES (?1, ?2)",
            params![a, project_id],
        )?;
        added.push(a.clone());
    }
    Ok(added)
}

pub fn team_of(conn: &Connection, project_id: &str) -> rusqlite::Result<Option<TeamRow>> {
    let Some((id, name, coordinator_id, limits)) = conn
        .query_row(
            "SELECT id, name, coordinator_id, limits FROM teams WHERE project_id = ?1",
            [project_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(None);
    };
    let mut st = conn
        .prepare("SELECT agent_id, role FROM team_members WHERE team_id = ?1 ORDER BY agent_id")?;
    let members = st
        .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(TeamRow {
        id,
        project_id: Some(project_id.to_owned()),
        name,
        coordinator_id,
        members,
        limits: super::from_json(0, &limits)?,
    }))
}

/// Sets the one team of a project (M3): coordinator and members replace the old ones.
pub fn set_team(
    conn: &Connection,
    project_id: &str,
    name: &str,
    coordinator_id: &str,
    members: &[(String, Option<String>)],
) -> rusqlite::Result<TeamRow> {
    let id = match team_of(conn, project_id)? {
        Some(t) => {
            conn.execute(
                concat!(
                    "UPDATE teams SET name = ?2, coordinator_id = ?3, updated_at = ",
                    now!(),
                    " WHERE id = ?1"
                ),
                params![t.id, name, coordinator_id],
            )?;
            conn.execute("DELETE FROM team_members WHERE team_id = ?1", [&t.id])?;
            t.id
        }
        None => {
            let id: String =
                conn.query_row("SELECT 'tem_' || lower(hex(randomblob(16)))", [], |r| {
                    r.get(0)
                })?;
            conn.execute(
                concat!(
                    "INSERT INTO teams (id, name, project_id, coordinator_id, limits, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, '{}', ",
                    now!(),
                    ", ",
                    now!(),
                    ")"
                ),
                params![id, name, project_id, coordinator_id],
            )?;
            id
        }
    };
    for (agent, role) in members {
        conn.execute(
            "INSERT INTO team_members (team_id, agent_id, role) VALUES (?1, ?2, ?3)",
            params![id, agent, role],
        )?;
    }
    Ok(team_of(conn, project_id)?.expect("just written"))
}

pub fn timeline_add(
    conn: &Connection,
    project_id: &str,
    kind: &str,
    agent_id: Option<&str>,
    ref_id: &str,
    summary: &str,
) -> rusqlite::Result<TimelineRow> {
    let summary: String = summary.chars().take(500).collect();
    conn.query_row(
        concat!(
            "INSERT INTO timeline (id, project_id, at, kind, agent_id, ref_id, summary)
             VALUES ('tml_' || lower(hex(randomblob(16))), ?1, ",
            now!(),
            ", ?2, ?3, ?4, ?5)
             RETURNING id, project_id, at, kind, agent_id, ref_id, summary"
        ),
        params![project_id, kind, agent_id, ref_id, summary],
        timeline_row,
    )
}

fn timeline_row(r: &Row) -> rusqlite::Result<TimelineRow> {
    Ok(TimelineRow {
        id: r.get(0)?,
        project_id: r.get(1)?,
        at: r.get(2)?,
        kind: r.get(3)?,
        agent_id: r.get(4)?,
        ref_id: r.get(5)?,
        summary: r.get(6)?,
    })
}

/// Newest first, `limit` entries before the cursor `(at, id)`; optional agent filter.
pub fn timeline_page(
    conn: &Connection,
    project_id: &str,
    agent_id: Option<&str>,
    before: Option<(&str, &str)>,
    limit: u32,
) -> rusqlite::Result<Vec<TimelineRow>> {
    let (at, id) = before.unwrap_or(("9999", "~"));
    let mut st = conn.prepare(
        "SELECT id, project_id, at, kind, agent_id, ref_id, summary FROM timeline
         WHERE project_id = ?1 AND (?2 IS NULL OR agent_id = ?2) AND (at, id) < (?3, ?4)
         ORDER BY at DESC, id DESC LIMIT ?5",
    )?;
    st.query_map(params![project_id, agent_id, at, id, limit], timeline_row)?
        .collect()
}
