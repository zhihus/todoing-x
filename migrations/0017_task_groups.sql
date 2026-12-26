CREATE TABLE IF NOT EXISTS task_groups (
    group_id    TEXT PRIMARY KEY CHECK (length(trim(group_id)) BETWEEN 1 AND 128),
    title       TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 256),
    goal        TEXT NOT NULL CHECK (length(trim(goal)) BETWEEN 1 AND 4096),
    done_when   TEXT NOT NULL CHECK (length(trim(done_when)) BETWEEN 1 AND 4096),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    created_by  TEXT NOT NULL CHECK (length(trim(created_by)) > 0)
);

CREATE TABLE IF NOT EXISTS task_group_members (
    group_id    TEXT NOT NULL REFERENCES task_groups(group_id) ON DELETE RESTRICT,
    task_id     INTEGER NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
    position    INTEGER NOT NULL CHECK (position >= 0),
    reason      TEXT NOT NULL CHECK (length(trim(reason)) BETWEEN 1 AND 2048),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (group_id, task_id),
    UNIQUE (task_id)
);

CREATE TABLE IF NOT EXISTS task_group_links (
    link_id     TEXT PRIMARY KEY CHECK (length(trim(link_id)) BETWEEN 1 AND 128),
    group_id    TEXT NOT NULL REFERENCES task_groups(group_id) ON DELETE RESTRICT,
    kind        TEXT NOT NULL CHECK (kind IN ('document', 'specification', 'url')),
    path        TEXT NOT NULL CHECK (length(trim(path)) BETWEEN 1 AND 1024),
    anchor      TEXT CHECK (anchor IS NULL OR length(trim(anchor)) BETWEEN 1 AND 256),
    answers     TEXT NOT NULL CHECK (length(trim(answers)) BETWEEN 1 AND 2048),
    open_when   TEXT NOT NULL CHECK (length(trim(open_when)) BETWEEN 1 AND 2048),
    required    INTEGER NOT NULL CHECK (required IN (0, 1)),
    position    INTEGER NOT NULL CHECK (position >= 0),
    created_at  TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_group_members_task ON task_group_members(task_id);
CREATE INDEX IF NOT EXISTS idx_group_members_order ON task_group_members(group_id, position);
CREATE INDEX IF NOT EXISTS idx_group_links_order ON task_group_links(group_id, position);
CREATE INDEX IF NOT EXISTS idx_groups_updated ON task_groups(updated_at);