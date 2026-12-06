//! Tables for shared project sources. Created in every build: identity switching moves these tables
//! between namespaces whether or not the `team` feature is compiled in.
use rusqlite::Connection;

const SCHEMA: &str = include_str!("team_sources.sql");

pub(crate) fn init_schema(db: &Connection) -> rusqlite::Result<()> {
    // Upgrade columns before creating indexes that reference them. Unknown historical
    // providers stay unknown; merely opening the app must never assign an account to them.
    for (table,fields) in [
        ("wechat_message_refs",vec![("provider_id","TEXT"),("captured_at","INTEGER")]),
        ("team_source_local",vec![("provider_id","TEXT"),("capture_ready","INTEGER NOT NULL DEFAULT 0"),("media_cursor","INTEGER NOT NULL DEFAULT 0"),("binding_lost","INTEGER NOT NULL DEFAULT 0"),("pending_state","TEXT")]),
        ("team_source_intents",vec![("provider_id","TEXT")]),
    ] {
        let columns:Vec<String>=db.prepare(&format!("PRAGMA table_info({table})"))?.query_map([],|r|r.get(1))?.collect::<rusqlite::Result<_>>()?;
        if !columns.is_empty(){for (name,ty) in fields {if !columns.iter().any(|c|c==name){db.execute(&format!("ALTER TABLE {table} ADD COLUMN {name} {ty}"),[])?;}}}
    }
    let index:Vec<String>=db.prepare("PRAGMA index_info(idx_wechat_message_server)")?.query_map([],|r|r.get(2))?.collect::<rusqlite::Result<_>>()?;
    if !index.is_empty()&&!index.iter().any(|c|c=="provider_id"){db.execute("DROP INDEX idx_wechat_message_server",[])?;}
    db.execute_batch(SCHEMA)?;
    db.execute_batch(include_str!("team_sources/bindings.sql"))?;
    let columns: Vec<String> = db.prepare("PRAGMA table_info(team_source_local)")?.query_map([], |r| r.get(1))?.collect::<rusqlite::Result<_>>()?;
    for (name, sql) in [("binding_lost", "INTEGER NOT NULL DEFAULT 0"), ("pending_state", "TEXT")] {
        if !columns.iter().any(|c| c == name) { db.execute(&format!("ALTER TABLE team_source_local ADD COLUMN {name} {sql}"), [])?; }
    }
    db.execute_batch("DROP TRIGGER IF EXISTS team_source_native_ref_added; DROP TRIGGER IF EXISTS team_source_native_ref_identified; DROP TRIGGER IF EXISTS team_source_message_deleted; DROP TRIGGER IF EXISTS team_source_share_moved; DROP TRIGGER IF EXISTS team_source_shares_deleted;")?;
    db.execute_batch(include_str!("team_sources_lifecycle.sql"))?;
    db.execute("UPDATE team_source_local SET state='paused',binding_lost=1,pending_state='paused',last_error='微信来源账号需要重新确认' WHERE platform='wechat-local' AND provider_id IS NULL AND state<>'revoked'",[])?;
    db.execute("UPDATE team_source_intents SET binding_lost=1 WHERE platform='wechat-local' AND provider_id IS NULL",[])?;
    db.execute("DELETE FROM team_source_outbox WHERE grant_id IN (SELECT id FROM team_source_local WHERE binding_lost=1)",[])?;
    Ok(())
}
