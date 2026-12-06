-- Explicit namespace partition; this intent ledger is not a materialized cache bank.
CREATE TABLE IF NOT EXISTS enterprise_project_pending (
 namespace_id TEXT NOT NULL,request_id TEXT NOT NULL,team_id TEXT NOT NULL,
 object_id TEXT,action TEXT NOT NULL,intent TEXT NOT NULL,payload TEXT NOT NULL,
 payload_hash TEXT NOT NULL,state TEXT NOT NULL CHECK(state IN ('pending','done','rejected')),
 receipt TEXT,error TEXT,created INTEGER NOT NULL,updated INTEGER NOT NULL,
 PRIMARY KEY(namespace_id,request_id)
);
CREATE INDEX IF NOT EXISTS enterprise_project_pending_state ON enterprise_project_pending(namespace_id,state,updated);
