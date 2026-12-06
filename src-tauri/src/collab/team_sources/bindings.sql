-- Materialized current identity only; namespace bank snapshots this table separately.
CREATE TABLE IF NOT EXISTS team_project_sources (
 id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id BETWEEN 1 AND 9007199254740991),
 owner INTEGER NOT NULL CHECK(owner>0),team_id TEXT NOT NULL,object_id TEXT NOT NULL,
 platform TEXT NOT NULL CHECK(platform='wechat-local'),chat_id TEXT NOT NULL,name TEXT NOT NULL,
 provider_id TEXT NOT NULL,enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
 created INTEGER NOT NULL,updated INTEGER NOT NULL,
 UNIQUE(owner,team_id,object_id,platform,chat_id)
);
CREATE TRIGGER IF NOT EXISTS team_project_source_disabled AFTER UPDATE OF enabled,provider_id ON team_project_sources
 WHEN NEW.enabled=0 OR OLD.provider_id IS NOT NEW.provider_id
BEGIN
 UPDATE team_source_intents SET binding_lost=1 WHERE project_id=-NEW.id;
 UPDATE team_source_local SET binding_lost=1,state='paused',pending_state='paused',last_error='企业来源绑定已改变，请重新确认共享范围'
  WHERE project_id=-NEW.id AND state<>'revoked';
 DELETE FROM team_source_outbox WHERE grant_id IN (SELECT id FROM team_source_local WHERE project_id=-NEW.id);
END;
CREATE TRIGGER IF NOT EXISTS team_project_source_deleted AFTER DELETE ON team_project_sources
BEGIN
 UPDATE team_source_intents SET binding_lost=1 WHERE project_id=-OLD.id;
 UPDATE team_source_local SET binding_lost=1,state='paused',pending_state='paused',last_error='企业来源绑定已停止，请重新确认共享范围'
  WHERE project_id=-OLD.id AND state<>'revoked';
 DELETE FROM team_source_outbox WHERE grant_id IN (SELECT id FROM team_source_local WHERE project_id=-OLD.id);
END;
