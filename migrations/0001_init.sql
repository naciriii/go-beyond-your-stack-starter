CREATE TABLE profiles (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    name             TEXT    NOT NULL,
    years_experience INTEGER NOT NULL,
    goal             TEXT    NOT NULL,
    created_at       TEXT    NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE profile_skills (
    profile_id INTEGER NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    name       TEXT    NOT NULL,
    skill_id   INTEGER,
    level      TEXT    NOT NULL CHECK (level IN ('beginner', 'intermediate', 'expert')),
    PRIMARY KEY (profile_id, name)
);

CREATE TABLE gap_items (
    profile_id INTEGER NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    name       TEXT    NOT NULL COLLATE NOCASE,
    skill_id   INTEGER,
    source     TEXT    NOT NULL,
    PRIMARY KEY (profile_id, name)
);

CREATE TABLE steps (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    profile_id    INTEGER NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    position      INTEGER NOT NULL,
    skill_name    TEXT    NOT NULL,
    title         TEXT    NOT NULL,
    description   TEXT    NOT NULL,
    est_hours     REAL    NOT NULL,
    transfer_hint TEXT,
    done          BOOLEAN NOT NULL DEFAULT 0,
    done_at       TEXT,
    source        TEXT    NOT NULL
);

-- Latest note from the AI (or why it was not used) per profile and feature.
CREATE TABLE ai_notes (
    profile_id INTEGER NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    kind       TEXT    NOT NULL,
    mode       TEXT    NOT NULL,
    message    TEXT    NOT NULL,
    created_at TEXT    NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (profile_id, kind)
);
