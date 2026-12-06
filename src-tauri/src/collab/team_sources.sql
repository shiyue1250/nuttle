-- Local source grants and encrypted durable outbox. Plain source keys never enter SQLite.
-- Local native locators are never part of a shared message projection.
CREATE TABLE IF NOT EXISTS wechat_message_refs (
  chat_id TEXT NOT NULL,
  entity_id TEXT NOT NULL,
  server_id TEXT,
  provider_id TEXT,
  captured_at INTEGER,
  ts INTEGER NOT NULL,
  locator TEXT NOT NULL,
  PRIMARY KEY(chat_id,entity_id)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_wechat_message_server ON wechat_message_refs(provider_id,chat_id,server_id) WHERE server_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_wechat_message_time ON wechat_message_refs(chat_id,ts);
CREATE TRIGGER IF NOT EXISTS wechat_message_ref_deleted AFTER DELETE ON entities
  WHEN OLD.platform='wechat-local' AND OLD.kind='message'
BEGIN
  DELETE FROM wechat_message_refs WHERE entity_id=OLD.id AND chat_id=json_extract(OLD.data,'$.chat_id');
END;
CREATE TABLE IF NOT EXISTS team_source_local (
  id TEXT PRIMARY KEY,
  team_id TEXT NOT NULL,
  object_id TEXT NOT NULL,
  project_id INTEGER NOT NULL,
  platform TEXT NOT NULL,
  chat_id TEXT NOT NULL,
  owner INTEGER NOT NULL,
  version INTEGER NOT NULL,
  since INTEGER NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('active','paused','revoked')),
  own_pub TEXT NOT NULL,
  key_wrap TEXT NOT NULL,
  scan_cursor INTEGER NOT NULL DEFAULT 0,
  acked_cursor INTEGER NOT NULL DEFAULT 0,
  heartbeat INTEGER,
  last_error TEXT,
  binding_lost INTEGER NOT NULL DEFAULT 0,
  pending_state TEXT,
  provider_id TEXT,
  capture_ready INTEGER NOT NULL DEFAULT 0,
  media_cursor INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS team_source_intents (
  user_id INTEGER NOT NULL,
  team_id TEXT NOT NULL,
  object_id TEXT NOT NULL,
  source TEXT NOT NULL,
  project_id INTEGER NOT NULL,
  platform TEXT NOT NULL,
  chat_id TEXT NOT NULL,
  request TEXT NOT NULL,
  key_wrap TEXT NOT NULL,
  own_pub TEXT NOT NULL,
  created INTEGER NOT NULL,
  binding_lost INTEGER NOT NULL DEFAULT 0,
  provider_id TEXT,
  PRIMARY KEY(user_id,team_id,object_id,source)
);
CREATE TABLE IF NOT EXISTS team_source_watch (
  user_id INTEGER NOT NULL,
  team_id TEXT NOT NULL,
  object_id TEXT NOT NULL,
  checked INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  enabled INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY(user_id,team_id,object_id)
);
-- user_id is the local reader, distinct from grant_json.owner (the original source owner).
CREATE TABLE IF NOT EXISTS team_source_received (
  user_id INTEGER NOT NULL,
  id TEXT NOT NULL,
  team_id TEXT NOT NULL,
  object_id TEXT NOT NULL,
  version INTEGER NOT NULL,
  grant_json TEXT NOT NULL,
  key_wrap TEXT,
  meta_json TEXT,
  checked INTEGER NOT NULL,
  PRIMARY KEY(user_id,id)
);
CREATE TABLE IF NOT EXISTS team_source_message_cache (
  user_id INTEGER NOT NULL,
  grant_id TEXT NOT NULL,
  version INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  message_id TEXT NOT NULL,
  ts INTEGER NOT NULL,
  data TEXT NOT NULL,
  PRIMARY KEY(user_id,grant_id,version,seq)
);
CREATE INDEX IF NOT EXISTS idx_team_source_local_owner ON team_source_local(owner,state);
CREATE INDEX IF NOT EXISTS idx_team_source_entity ON entities(platform,kind,json_extract(data,'$.chat_id')) WHERE kind='message';
CREATE TABLE IF NOT EXISTS team_source_outbox (
  grant_id TEXT NOT NULL,
  version INTEGER NOT NULL,
  batch_id TEXT NOT NULL,
  payload TEXT NOT NULL,
  through_cursor INTEGER NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  created INTEGER NOT NULL,
  PRIMARY KEY(grant_id,version,batch_id)
);

CREATE TABLE IF NOT EXISTS team_source_media_upload (
  owner INTEGER NOT NULL,
  grant_id TEXT NOT NULL,
  version INTEGER NOT NULL,
  provider_id TEXT,
  entity_id TEXT NOT NULL,
  message_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  object_id TEXT,
  manifest TEXT NOT NULL DEFAULT '{}',
  state TEXT NOT NULL CHECK(state IN ('preparing','queued','ready','unavailable')),
  retry_at INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  created INTEGER NOT NULL,
  PRIMARY KEY(grant_id,version,message_id,kind)
);
CREATE INDEX IF NOT EXISTS idx_team_media_due ON team_source_media_upload(owner,grant_id,version,state,retry_at);
CREATE TABLE IF NOT EXISTS team_source_media_parts (
  grant_id TEXT NOT NULL,
  version INTEGER NOT NULL,
  object_id TEXT NOT NULL,
  part INTEGER NOT NULL,
  digest TEXT NOT NULL,
  bytes INTEGER NOT NULL,
  ct TEXT NOT NULL,
  PRIMARY KEY(grant_id,version,object_id,part)
);
