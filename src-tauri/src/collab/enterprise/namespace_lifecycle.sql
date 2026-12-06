-- Personal bindings are shared local inputs, so a change must stop the corresponding
-- source even while its identity is not selected. Working-table triggers remain unchanged.
CREATE TRIGGER IF NOT EXISTS team_namespace_project_deleted AFTER DELETE ON work_projects
BEGIN
  UPDATE team_namespace_rows SET row_json=json_set(row_json,'$.binding_lost',1,
    '$.state',CASE WHEN json_extract(row_json,'$.state')='revoked' THEN 'revoked' ELSE 'paused' END,
    '$.pending_state',CASE WHEN json_extract(row_json,'$.state')='revoked' THEN NULL ELSE 'paused' END,
    '$.last_error',CASE WHEN json_extract(row_json,'$.state')='revoked' THEN json_extract(row_json,'$.last_error') ELSE '原个人项目已删除，来源已停发' END)
    WHERE table_name='team_source_local' AND json_extract(row_json,'$.project_id')=OLD.id;
  UPDATE team_namespace_rows SET row_json=json_set(row_json,'$.binding_lost',1)
    WHERE table_name='team_source_intents' AND json_extract(row_json,'$.project_id')=OLD.id;
  DELETE FROM team_namespace_rows WHERE table_name IN ('team_source_outbox','team_source_media_upload','team_source_media_parts')
    AND EXISTS(SELECT 1 FROM team_namespace_rows p WHERE p.namespace_id=team_namespace_rows.namespace_id
      AND p.table_name='team_source_local' AND json_extract(p.row_json,'$.id')=json_extract(team_namespace_rows.row_json,'$.grant_id')
      AND json_extract(p.row_json,'$.binding_lost')=1);
END;
CREATE TRIGGER IF NOT EXISTS team_namespace_binding_removed AFTER UPDATE OF convos ON work_projects
BEGIN
  UPDATE team_namespace_rows SET row_json=json_set(row_json,'$.binding_lost',1,
    '$.state',CASE WHEN json_extract(row_json,'$.state')='revoked' THEN 'revoked' ELSE 'paused' END,
    '$.pending_state',CASE WHEN json_extract(row_json,'$.state')='revoked' THEN NULL ELSE 'paused' END,
    '$.last_error',CASE WHEN json_extract(row_json,'$.state')='revoked' THEN json_extract(row_json,'$.last_error') ELSE '群聊已解绑，重新共享需要确认范围' END)
    WHERE table_name='team_source_local' AND json_extract(row_json,'$.project_id')=NEW.id AND NOT EXISTS
      (SELECT 1 FROM json_each(NEW.convos) c WHERE json_extract(c.value,'$.platform')=json_extract(team_namespace_rows.row_json,'$.platform')
        AND json_extract(c.value,'$.chat_id')=json_extract(team_namespace_rows.row_json,'$.chat_id'));
  UPDATE team_namespace_rows SET row_json=json_set(row_json,'$.binding_lost',1)
    WHERE table_name='team_source_intents' AND json_extract(row_json,'$.project_id')=NEW.id AND NOT EXISTS
      (SELECT 1 FROM json_each(NEW.convos) c WHERE json_extract(c.value,'$.platform')=json_extract(team_namespace_rows.row_json,'$.platform')
        AND json_extract(c.value,'$.chat_id')=json_extract(team_namespace_rows.row_json,'$.chat_id'));
  DELETE FROM team_namespace_rows WHERE table_name IN ('team_source_outbox','team_source_media_upload','team_source_media_parts')
    AND EXISTS(SELECT 1 FROM team_namespace_rows p WHERE p.namespace_id=team_namespace_rows.namespace_id
      AND p.table_name='team_source_local' AND json_extract(p.row_json,'$.id')=json_extract(team_namespace_rows.row_json,'$.grant_id')
      AND json_extract(p.row_json,'$.binding_lost')=1);
END;
CREATE TRIGGER IF NOT EXISTS team_namespace_message_deleted AFTER DELETE ON entities WHEN OLD.kind='message'
BEGIN
  UPDATE team_namespace_rows SET row_json=json_set(row_json,'$.scan_cursor',0,'$.acked_cursor',0,'$.media_cursor',0)
    WHERE table_name='team_source_local' AND json_extract(row_json,'$.platform')=OLD.platform
      AND json_extract(row_json,'$.chat_id')=json_extract(OLD.data,'$.chat_id') AND json_extract(row_json,'$.scan_cursor')>=OLD.rowid;
END;
CREATE TRIGGER IF NOT EXISTS team_namespace_native_added AFTER INSERT ON wechat_message_refs
BEGIN
  UPDATE team_namespace_rows SET row_json=json_set(row_json,'$.scan_cursor',0,'$.acked_cursor',0,'$.media_cursor',0)
    WHERE table_name='team_source_local' AND json_extract(row_json,'$.platform')='wechat-local'
      AND json_extract(row_json,'$.chat_id')=NEW.chat_id AND json_extract(row_json,'$.provider_id')=NEW.provider_id
      AND json_extract(row_json,'$.scan_cursor')>=(SELECT rowid FROM entities WHERE platform='wechat-local' AND kind='message' AND id=NEW.entity_id);
END;
CREATE TRIGGER IF NOT EXISTS team_namespace_native_identified AFTER UPDATE OF provider_id ON wechat_message_refs
  WHEN OLD.provider_id IS NOT NEW.provider_id
BEGIN
  UPDATE team_namespace_rows SET row_json=json_set(row_json,'$.scan_cursor',0,'$.acked_cursor',0,'$.media_cursor',0)
    WHERE table_name='team_source_local' AND json_extract(row_json,'$.platform')='wechat-local'
      AND json_extract(row_json,'$.chat_id')=NEW.chat_id AND json_extract(row_json,'$.provider_id')=NEW.provider_id
      AND json_extract(row_json,'$.scan_cursor')>=(SELECT rowid FROM entities WHERE platform='wechat-local' AND kind='message' AND id=NEW.entity_id);
END;
