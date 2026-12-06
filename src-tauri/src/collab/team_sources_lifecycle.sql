CREATE INDEX IF NOT EXISTS idx_team_source_local_binding ON team_source_local(project_id,platform,chat_id);
-- A newly identified old row must become eligible even if an earlier scan skipped it.
CREATE TRIGGER IF NOT EXISTS team_source_native_ref_added AFTER INSERT ON wechat_message_refs
BEGIN
  UPDATE team_source_local SET scan_cursor=0,acked_cursor=0,media_cursor=0 WHERE platform='wechat-local'
    AND chat_id=NEW.chat_id AND provider_id=NEW.provider_id
    AND scan_cursor>=(SELECT rowid FROM entities WHERE platform='wechat-local' AND kind='message' AND id=NEW.entity_id);
END;
CREATE TRIGGER IF NOT EXISTS team_source_native_ref_identified AFTER UPDATE OF provider_id ON wechat_message_refs
  WHEN OLD.provider_id IS NOT NEW.provider_id
BEGIN
  UPDATE team_source_local SET scan_cursor=0,acked_cursor=0,media_cursor=0 WHERE platform='wechat-local'
    AND chat_id=NEW.chat_id AND provider_id=NEW.provider_id
    AND scan_cursor>=(SELECT rowid FROM entities WHERE platform='wechat-local' AND kind='message' AND id=NEW.entity_id);
END;
CREATE TRIGGER IF NOT EXISTS team_source_message_deleted AFTER DELETE ON entities WHEN OLD.kind='message'
BEGIN
  UPDATE team_source_local SET scan_cursor=0,acked_cursor=0,media_cursor=0
    WHERE platform=OLD.platform AND chat_id=json_extract(OLD.data,'$.chat_id') AND scan_cursor>=OLD.rowid;
END;
CREATE TRIGGER IF NOT EXISTS team_source_media_invalidated AFTER UPDATE OF version,binding_lost,state,provider_id ON team_source_local
BEGIN
  DELETE FROM team_source_media_parts WHERE grant_id=NEW.id AND (version<>NEW.version OR NEW.binding_lost=1 OR NEW.state='revoked' OR OLD.provider_id IS NOT NEW.provider_id);
  DELETE FROM team_source_media_upload WHERE grant_id=NEW.id AND (version<>NEW.version OR NEW.binding_lost=1 OR NEW.state='revoked' OR provider_id IS NOT NEW.provider_id);
END;
CREATE TRIGGER IF NOT EXISTS team_source_share_moved AFTER UPDATE OF v ON settings WHEN NEW.k='team_shares'
BEGIN
  UPDATE team_source_intents SET binding_lost=1 WHERE project_id>0 AND (
    json_extract(CASE WHEN json_valid(NEW.v) THEN NEW.v ELSE '{}' END,'$."project:'||project_id||'".team') IS NOT team_id OR
    COALESCE(json_extract(CASE WHEN json_valid(NEW.v) THEN NEW.v ELSE '{}' END,'$."project:'||project_id||'".parent'),json_extract(CASE WHEN json_valid(NEW.v) THEN NEW.v ELSE '{}' END,'$."project:'||project_id||'".obj')) IS NOT object_id);
  UPDATE team_source_local SET state='paused',binding_lost=1,pending_state='paused',last_error='项目共享位置已改变，来源已停发'
    WHERE project_id>0 AND state<>'revoked' AND (
      json_extract(CASE WHEN json_valid(NEW.v) THEN NEW.v ELSE '{}' END,'$."project:'||project_id||'".team') IS NOT team_id OR
      COALESCE(json_extract(CASE WHEN json_valid(NEW.v) THEN NEW.v ELSE '{}' END,'$."project:'||project_id||'".parent'),json_extract(CASE WHEN json_valid(NEW.v) THEN NEW.v ELSE '{}' END,'$."project:'||project_id||'".obj')) IS NOT object_id);
  DELETE FROM team_source_outbox WHERE grant_id IN (SELECT id FROM team_source_local WHERE project_id>0 AND binding_lost=1);
END;
CREATE TRIGGER IF NOT EXISTS team_source_shares_deleted AFTER DELETE ON settings WHEN OLD.k='team_shares'
BEGIN
  UPDATE team_source_intents SET binding_lost=1 WHERE project_id>0;
  UPDATE team_source_local SET state='paused',binding_lost=1,pending_state='paused',last_error='项目已取消共享，来源已停发' WHERE project_id>0 AND state<>'revoked';
  DELETE FROM team_source_outbox WHERE grant_id IN (SELECT id FROM team_source_local WHERE project_id>0);
END;
CREATE TRIGGER IF NOT EXISTS team_source_binding_removed AFTER UPDATE OF convos ON work_projects
BEGIN
  UPDATE team_source_intents SET binding_lost=1 WHERE project_id=NEW.id AND NOT EXISTS
    (SELECT 1 FROM json_each(NEW.convos) c WHERE json_extract(c.value,'$.platform')=team_source_intents.platform
      AND json_extract(c.value,'$.chat_id')=team_source_intents.chat_id);
  UPDATE team_source_local SET state='paused',binding_lost=1,pending_state='paused',last_error='群聊已解绑，重新共享需要确认范围'
    WHERE project_id=NEW.id AND state<>'revoked' AND NOT EXISTS
      (SELECT 1 FROM json_each(NEW.convos) c WHERE json_extract(c.value,'$.platform')=team_source_local.platform
        AND json_extract(c.value,'$.chat_id')=team_source_local.chat_id);
  DELETE FROM team_source_outbox WHERE grant_id IN
    (SELECT id FROM team_source_local WHERE project_id=NEW.id AND binding_lost=1);
END;
CREATE TRIGGER IF NOT EXISTS team_source_project_deleted AFTER DELETE ON work_projects
BEGIN
  UPDATE team_source_intents SET binding_lost=1 WHERE project_id=OLD.id;
  UPDATE team_source_local SET state='paused',binding_lost=1,pending_state='paused',last_error='原个人项目已删除，来源已停发'
    WHERE project_id=OLD.id AND state<>'revoked';
  DELETE FROM team_source_outbox WHERE grant_id IN (SELECT id FROM team_source_local WHERE project_id=OLD.id);
END;
