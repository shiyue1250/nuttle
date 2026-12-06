CREATE TABLE IF NOT EXISTS team_namespaces (
  id TEXT PRIMARY KEY,kind TEXT NOT NULL CHECK(kind IN ('legacy','public','enterprise')),
  endpoint TEXT NOT NULL,instance_id TEXT NOT NULL,user_id INTEGER NOT NULL,
  created INTEGER NOT NULL,updated INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS team_namespace_active (
  id INTEGER PRIMARY KEY CHECK(id=1),namespace_id TEXT NOT NULL,epoch INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS team_namespace_tables (
  namespace_id TEXT NOT NULL,table_name TEXT NOT NULL,columns_json TEXT NOT NULL,
  PRIMARY KEY(namespace_id,table_name)
);
CREATE TABLE IF NOT EXISTS team_namespace_rows (
  namespace_id TEXT NOT NULL,table_name TEXT NOT NULL,row_key TEXT NOT NULL,row_json TEXT NOT NULL,
  PRIMARY KEY(namespace_id,table_name,row_key)
);
CREATE INDEX IF NOT EXISTS team_namespace_lifecycle ON team_namespace_rows(table_name,namespace_id);
CREATE TABLE IF NOT EXISTS enterprise_connections (
  namespace_id TEXT PRIMARY KEY,endpoint TEXT NOT NULL,instance_id TEXT NOT NULL,user_id INTEGER NOT NULL,
  email TEXT NOT NULL,role TEXT NOT NULL CHECK(role IN ('admin','member','guest')),server_pub TEXT NOT NULL,
  credential TEXT NOT NULL,license TEXT,auth_state TEXT NOT NULL CHECK(auth_state IN ('active','invalid')),
  updated INTEGER NOT NULL,session_version TEXT NOT NULL DEFAULT ''
);
