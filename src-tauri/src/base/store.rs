//! SQLite 落库 + 字段提取 + 备份 + 重跑。sniff.py 里除了路由和 MCP 之外的全部逻辑。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{params, Connection, OptionalExtension, Params, Row};
use serde_json::{json, Map, Value};

pub type Obj = Map<String, Value>;
pub type Shared = Arc<App>;

pub struct App {
    pub db: Mutex<Connection>,
    /// 闲着的只读连接（见 Reader）
    readers: Arc<Mutex<Vec<Connection>>>,
    pub data: PathBuf,
    pub db_path: PathBuf,
    pub exports: PathBuf,
    pub covers: PathBuf,
    pub backups: PathBuf,
    /// 扩展心跳，用于控制台诊断
    pub last_config: AtomicI64,
    pub last_ingest: AtomicI64,
    /// 扩展自报：实际注入了几个平台（-1 = 还没报过），以及最近一次注册错误
    pub ext_scripts: AtomicI64,
    pub ext_err: Mutex<String>,
    /// 扩展自报：浏览器里开着的网站（去重后的 host + 标题），控制台据此列出「发现的网站」供一键加平台
    pub tabs: Mutex<Value>,
    /// 扩展自报的版本号和报上来的时间；老版本不报 = 空串。同时开着几份扩展（两个浏览器，或开发版和商店版）时记新的那份
    pub ext_ver: Mutex<(String, i64)>,
    /// 系统代理采集的状态：代理是否在跑、错误、证书与系统代理开关。只在启动和操作时更新，轮询只读它
    pub proxy: Mutex<Value>,
}

/// 代码里写死的提取器（已逐字段核对过的）
pub const BUILTIN: &[&str] = &["ecListSelectionSpuItems"];

pub const FIELDS_DOC: &str = "id (required) title short_title shop price commission commission_rate \
month_sales cumulative_sales stock shop_rating cover; fields starting with extra. are collected into the extra field";

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS raw (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  ts      INTEGER NOT NULL,
  source  TEXT NOT NULL,
  host    TEXT NOT NULL,
  path    TEXT NOT NULL,
  url     TEXT NOT NULL,
  body    TEXT NOT NULL,
  -- 正文字节数：统计接口大小时不用读整段正文
  bytes   INTEGER
);
CREATE INDEX IF NOT EXISTS idx_raw_path ON raw(path);

CREATE TABLE IF NOT EXISTS products (
  id              TEXT PRIMARY KEY,
  title           TEXT,
  short_title     TEXT,
  shop            TEXT,
  price           REAL,
  commission      REAL,
  commission_rate REAL,
  month_sales     INTEGER,
  cumulative_sales INTEGER,
  stock           INTEGER,
  shop_rating     REAL,
  cover           TEXT,
  source          TEXT,
  extra           TEXT,
  first_seen      INTEGER,
  last_seen       INTEGER
);
CREATE INDEX IF NOT EXISTS idx_prod_comm  ON products(commission DESC);
CREATE INDEX IF NOT EXISTS idx_prod_sales ON products(month_sales DESC);

CREATE TABLE IF NOT EXISTS settings (k TEXT PRIMARY KEY, v TEXT);
-- 囤囤鼠自己调模型的 token（llm.rs flush_usage）：按天 · 服务商 · 模型 · 用途（Bot / 数据处理）累计
CREATE TABLE IF NOT EXISTS bot_desk (
  namespace TEXT NOT NULL, kind TEXT NOT NULL, id TEXT NOT NULL,
  rev INTEGER NOT NULL, updated INTEGER NOT NULL, body TEXT NOT NULL,
  PRIMARY KEY(namespace,kind,id)
);
CREATE INDEX IF NOT EXISTS bot_desk_recent ON bot_desk(namespace,kind,updated DESC);
CREATE TABLE IF NOT EXISTS bot_flow_receipts (
  namespace TEXT NOT NULL, op TEXT NOT NULL, model TEXT NOT NULL, input_hash TEXT NOT NULL,
  status TEXT NOT NULL, started INTEGER NOT NULL, ended INTEGER, result TEXT,
  PRIMARY KEY(namespace,op)
);
CREATE TABLE IF NOT EXISTS llm_usage (day TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL, tag TEXT NOT NULL, input INTEGER NOT NULL DEFAULT 0, output INTEGER NOT NULL DEFAULT 0, cached INTEGER NOT NULL DEFAULT 0, calls INTEGER NOT NULL DEFAULT 0, cost REAL NOT NULL DEFAULT 0, PRIMARY KEY (day, provider, model, tag));
-- 接口用途：市场平台包标注的（按 match 子串 + 包的域名匹配），和用户自己填的（host+path 精确）
CREATE TABLE IF NOT EXISTS iface_labels (
  pack  TEXT NOT NULL,
  match TEXT NOT NULL,
  label TEXT NOT NULL,
  hosts TEXT NOT NULL,
  PRIMARY KEY (pack, match)
);
CREATE TABLE IF NOT EXISTS iface_notes (
  host TEXT NOT NULL,
  path TEXT NOT NULL,
  note TEXT NOT NULL,
  PRIMARY KEY (host, path)
);
-- 关掉的接口（host + path 精确匹配）。接口默认全开，关掉的插件不再上报
CREATE TABLE IF NOT EXISTS muted (
  host    TEXT NOT NULL,
  path    TEXT NOT NULL,
  created INTEGER,
  PRIMARY KEY (host, path)
);

CREATE TABLE IF NOT EXISTS mappings (
  pattern   TEXT PRIMARY KEY,
  item_path TEXT,
  fields    TEXT,
  note      TEXT,
  created   INTEGER
);

-- 实体层：映射卡的产出统一落这里，按「平台 + 实体类型 + id」唯一；source 保留规则名，兼容按来源查
CREATE TABLE IF NOT EXISTS entities (
  platform     TEXT NOT NULL,
  kind         TEXT NOT NULL,      -- comment / note / variation …；用户自己登记的旧映射用规则名
  id           TEXT NOT NULL,
  source       TEXT NOT NULL,      -- 产出它的规则名（映射 pattern）
  data         TEXT NOT NULL,      -- 提取后的字段 JSON，含 extra.*
  card         TEXT,               -- 产出它的映射卡 id
  card_version TEXT,
  first_seen   INTEGER,
  last_seen    INTEGER,
  seen_count   INTEGER NOT NULL DEFAULT 1,   -- 采到次数；老库由 open() 里的 ALTER 补上
  PRIMARY KEY (platform, kind, id)
);
CREATE INDEX IF NOT EXISTS idx_ent_src  ON entities(source, last_seen, first_seen, platform, kind);
-- 只按类型查的（直播场次、会话、聊天消息）：没有它要翻整张表，22 场直播读 0.35 秒
CREATE INDEX IF NOT EXISTS idx_ent_k      ON entities(kind);
-- 首页按平台 / 类型 / 时间的统计只读这个索引：data 列排在两个时间前面，不走索引就得把每行的正文一起读出来
CREATE INDEX IF NOT EXISTS idx_ent_time   ON entities(platform, kind, first_seen, last_seen);

-- 收藏：人在控制台点的星标。标签只留收藏，tag 列恒为「收藏」
CREATE TABLE IF NOT EXISTS entity_tags (
  platform TEXT NOT NULL,
  kind     TEXT NOT NULL,
  id       TEXT NOT NULL,
  tag      TEXT NOT NULL,
  note     TEXT,
  by       TEXT NOT NULL,        -- human
  ts       INTEGER,
  PRIMARY KEY (platform, kind, id, tag)
);
CREATE INDEX IF NOT EXISTS idx_etag_tag ON entity_tags(tag);

-- 平台层：插件只在这些域名上注入采集脚本，别的网站零开销
CREATE TABLE IF NOT EXISTS platforms (
  host    TEXT PRIMARY KEY,   -- 域名，可带 *. 前缀匹配子域
  label   TEXT,
  enabled INTEGER NOT NULL DEFAULT 1,
  created INTEGER
);

-- 插件上报的资源：视频 / 图片等，data 是 res-downloader 的 ResourceCandidate 原样 JSON
CREATE TABLE IF NOT EXISTS resources (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  plugin     TEXT NOT NULL,
  gkey       TEXT NOT NULL,     -- groupKey / dedupeKey / id / 首个轨道地址，同插件内合并用
  kind       TEXT,              -- media.video / media.image …
  title      TEXT,
  cover      TEXT,
  data       TEXT NOT NULL,
  first_seen INTEGER,
  last_seen  INTEGER,
  UNIQUE (plugin, gkey)
);
CREATE INDEX IF NOT EXISTS idx_resources_seen ON resources(last_seen);

-- 下载任务：一条资源一条任务，重试复用；进行中的字节数只在内存里，结束时写回
CREATE TABLE IF NOT EXISTS downloads (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  resource_id INTEGER UNIQUE,
  plugin      TEXT,
  title       TEXT,
  cover       TEXT,
  state       TEXT NOT NULL,   -- queued / downloading / processing / done / failed
  bytes       INTEGER,
  total       INTEGER,
  path        TEXT,
  error       TEXT,
  created     INTEGER NOT NULL,
  updated     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_downloads_created ON downloads(created);

-- 使用统计：按天 × 项目（路由模板 / page:页面 / mcp:工具）的次数，发出去就删
CREATE TABLE IF NOT EXISTS usage_counts (
  day  TEXT NOT NULL,     -- 本地日期 YYYY-MM-DD
  key  TEXT NOT NULL,
  n    INTEGER NOT NULL,
  PRIMARY KEY (day, key)
);

-- Agent 调用记录：MCP 每次工具调用一行，只留最近 MCP_CALLS_KEEP 条
CREATE TABLE IF NOT EXISTS mcp_calls (
  id    INTEGER PRIMARY KEY AUTOINCREMENT,
  ts    INTEGER NOT NULL,
  tool  TEXT NOT NULL,
  args  TEXT,               -- 参数 JSON，截到 500 字符
  n     INTEGER,            -- 返回条数（能认出列表时），否则 NULL
  bytes INTEGER,            -- 返回给 Agent 的文本字节数
  ms    INTEGER,
  ok    INTEGER NOT NULL,
  err   TEXT,
  caller TEXT NOT NULL DEFAULT ''  -- 谁调的：本机空、云端 AI 为 cloud
);

-- 用户反馈：先存本机，再推到服务器；推不出去就留着等下次（启动时 / 下次提交时重试）
CREATE TABLE IF NOT EXISTS feedback (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  uid        TEXT NOT NULL UNIQUE,   -- 本条的随机 id，服务器按它去重（重试不会重复收）
  created    INTEGER NOT NULL,
  platform   TEXT NOT NULL,          -- 插件页平台卡 id（xiaohongshu / x / reddit …）
  kind       TEXT NOT NULL,          -- request = 想要的数据 / 功能；problem = 遇到问题
  text       TEXT NOT NULL,
  contact    TEXT,                   -- 选填的联系方式
  diag       TEXT,                   -- 用户勾选并看过的诊断信息 JSON；不含采集内容
  status     TEXT NOT NULL DEFAULT 'pending',   -- pending / sent
  attempts   INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  sent_at    INTEGER,
  -- 服务器那边的处理状态与给你的回复（待处理 / 已回复 / 已排期 / 不做），reply_seen = 在囤囤鼠里看过这条回复
  server_status TEXT,
  reply      TEXT,
  replied_at INTEGER,
  reply_seen INTEGER NOT NULL DEFAULT 0
);

-- 洞察：一次分析 = 一个任务；Agent 交回的结论条目单独一张表，引用已逐条核对过
CREATE TABLE IF NOT EXISTS insight_jobs (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  scenario TEXT NOT NULL,        -- demand / pain / summary
  title    TEXT NOT NULL,
  scope    TEXT NOT NULL,        -- {platforms, days, fav, items}
  status   TEXT NOT NULL,        -- waiting / done
  contents INTEGER,             -- 建任务时的条数快照
  comments INTEGER,
  report   TEXT,
  headline TEXT,                 -- 一句话结论
  executor TEXT,                 -- agent:<客户端名>；第二期 builtin:<模型>
  dropped  INTEGER NOT NULL DEFAULT 0,   -- 交回时对不上实体、被丢弃的引用数
  created  INTEGER NOT NULL,
  updated  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS insight_items (
  job_id    INTEGER NOT NULL,
  rank      INTEGER NOT NULL,
  title     TEXT NOT NULL,
  detail    TEXT,
  count     INTEGER,
  level     TEXT,                -- high / mid / low：信号强弱
  tag       TEXT,                -- 类别，如「付费意愿」
  support   TEXT,                -- 印证度 JSON {platforms, people, against}
  platforms TEXT,                -- JSON 数组，由有效引用算出
  evidence  TEXT,                -- JSON [{platform,kind,id,quote}]
  src       TEXT,                -- 简报条目的来源 JSON {type: claim|work|other|repeat, …}
  PRIMARY KEY (job_id, rank)
);

-- 原貌版本：文字类字段变了时，被替换下来的旧版本。每条内容最多留 20 个
CREATE TABLE IF NOT EXISTS entity_versions (
  platform    TEXT NOT NULL,
  kind        TEXT NOT NULL,
  id          TEXT NOT NULL,
  data        TEXT NOT NULL,
  seen_until  INTEGER NOT NULL,    -- 旧版本最后一次被采到的时间
  replaced_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS entity_versions_key ON entity_versions(platform, kind, id, replaced_at);

-- 人对洞察结论的判断：采纳 / 驳回 + 一句话。按任务 + 结论标题记，AI 重新交回结果时不会被冲掉；AI 只读不写
CREATE TABLE IF NOT EXISTS insight_verdicts (
  job_id  INTEGER NOT NULL,
  title   TEXT NOT NULL,
  verdict TEXT NOT NULL,          -- adopt / reject
  note    TEXT NOT NULL DEFAULT '',
  at      INTEGER NOT NULL,
  PRIMARY KEY (job_id, title)
);

-- Webhook 推送：用户自己填的地址；签名密钥存系统凭据管理器，不进库
-- Preserve nested group forwards locally without expanding external message payloads.
CREATE TABLE IF NOT EXISTS wechat_forward_records (
  chat_id TEXT NOT NULL, entity_id TEXT NOT NULL, title TEXT NOT NULL, items TEXT NOT NULL,
  PRIMARY KEY(chat_id,entity_id)
);
CREATE TRIGGER IF NOT EXISTS wechat_forward_drop AFTER DELETE ON entities
WHEN OLD.platform='wechat-local' AND OLD.kind='message'
BEGIN
  DELETE FROM wechat_forward_records WHERE chat_id=json_extract(OLD.data,'$.chat_id') AND entity_id=OLD.id;
END;
CREATE TABLE IF NOT EXISTS push_targets (
  id        INTEGER PRIMARY KEY AUTOINCREMENT,
  name      TEXT NOT NULL,
  url       TEXT NOT NULL,
  format    TEXT NOT NULL DEFAULT 'json',    -- json / wecom / dingtalk / feishu_bitable / feishu / bark / ntfy
  platforms TEXT NOT NULL DEFAULT '[]',      -- 平台清单 id，空 = 全部
  comments  INTEGER NOT NULL DEFAULT 0,      -- 连评论、消息一起推
  insights  INTEGER NOT NULL DEFAULT 1,      -- 洞察完成、判断改了、知识编出新方案时推（含后两样）
  follows   INTEGER NOT NULL DEFAULT 0,      -- 关注的群 / 作者 / 关键词有新内容就推，不受平台与评论开关限制
  contents  INTEGER NOT NULL DEFAULT 1,      -- 新采集的内容（按平台范围、评论开关）；关掉只推简报分析与关注
  enabled   INTEGER NOT NULL DEFAULT 1,
  since     INTEGER NOT NULL,                -- 只推这之后进来的
  created   INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS push_queue (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  target_id  INTEGER NOT NULL,
  ref        TEXT NOT NULL,
  event      TEXT NOT NULL,                  -- content / insight
  body       TEXT NOT NULL,
  state      TEXT NOT NULL DEFAULT 'pending', -- pending / sent / failed
  attempts   INTEGER NOT NULL DEFAULT 0,
  next_at    INTEGER NOT NULL,
  last_error TEXT,
  created    INTEGER NOT NULL,
  sent_at    INTEGER,
  UNIQUE (target_id, ref)
);
CREATE INDEX IF NOT EXISTS push_queue_due ON push_queue(state, next_at);
CREATE TABLE IF NOT EXISTS push_failure_receipts (
  queue_id INTEGER PRIMARY KEY REFERENCES push_queue(id) ON DELETE CASCADE,
  scope TEXT NOT NULL,
  code INTEGER NOT NULL,
  attempts INTEGER NOT NULL,
  requested INTEGER NOT NULL DEFAULT 0
);

-- 待批准：AI 发起、要人批准的动作。表是通用的，后续动作只加 action 取值
CREATE TABLE IF NOT EXISTS approvals (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  action   TEXT NOT NULL,                -- install / uninstall / part_on / part_off
  platform TEXT,
  part     TEXT,
  payload  TEXT NOT NULL DEFAULT '{}',
  reason   TEXT NOT NULL DEFAULT '',
  state    TEXT NOT NULL DEFAULT 'pending',  -- pending / approved / rejected / failed
  note     TEXT NOT NULL DEFAULT '',
  created  INTEGER NOT NULL,
  decided  INTEGER
);
CREATE INDEX IF NOT EXISTS approvals_state ON approvals(state, created);

-- 分享沉淀：关注的群里别人分享的链接 / 文件，同一链接一行；category 空 = 模型还没看。归入主题走 kb_links
CREATE TABLE IF NOT EXISTS shares (
  key      TEXT PRIMARY KEY,                    -- links::url_key 或 file:<文件名>
  category TEXT NOT NULL DEFAULT '',            -- doc / tool / article / event / news / promo
  title    TEXT NOT NULL DEFAULT '',
  note     TEXT NOT NULL DEFAULT '',
  topic_id INTEGER,                             -- 模型建议的主题（没归）
  url      TEXT NOT NULL DEFAULT '',
  host     TEXT NOT NULL DEFAULT '',
  card     TEXT NOT NULL DEFAULT '',            -- 卡片标题 / 文件名
  source   TEXT NOT NULL DEFAULT '',            -- 公众号名、知识星球
  msgs     TEXT NOT NULL DEFAULT '[]',          -- [{id, chat_id, from, ts, text}]
  first_ts INTEGER NOT NULL DEFAULT 0,
  last_ts  INTEGER NOT NULL DEFAULT 0,
  updated  INTEGER NOT NULL DEFAULT 0
);

-- 群里的问答：一个提问一行（q_id = 提问那条消息的实体 id）；status 只认提问人的表态。归入主题走 kb_links（挂在提问消息上）
CREATE TABLE IF NOT EXISTS qas (
  id        INTEGER PRIMARY KEY AUTOINCREMENT,
  q_id      TEXT NOT NULL UNIQUE,
  chat_id   TEXT NOT NULL,
  q_ts      INTEGER NOT NULL,
  asker     TEXT NOT NULL DEFAULT '',
  answerers TEXT NOT NULL DEFAULT '[]',
  question  TEXT NOT NULL,
  answer    TEXT NOT NULL DEFAULT '',
  points    TEXT NOT NULL DEFAULT '[]',          -- [{text, who:[]}]
  status    TEXT NOT NULL DEFAULT 'answered',    -- solved / answered / unsolved
  topic_id  INTEGER,                             -- 模型建议的主题
  msgs      TEXT NOT NULL DEFAULT '[]',          -- [{id, from, ts, text, role: q|a|after}]
  created   INTEGER NOT NULL
);

-- 知识成长：分类 = 一个不变的需求，方案随时间演进
CREATE TABLE IF NOT EXISTS kb_topics (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  name       TEXT NOT NULL UNIQUE,
  need       TEXT NOT NULL DEFAULT '',       -- 一句话：要解决什么
  keywords   TEXT NOT NULL DEFAULT '[]',     -- 给模型的线索，可空
  summary    TEXT NOT NULL DEFAULT '',       -- 编译出的现状
  summary_at INTEGER,
  created    INTEGER NOT NULL,
  updated    INTEGER NOT NULL
);
-- 内容归到分类：人摘掉的留一行 removed=1，AI 不再挂回来
CREATE TABLE IF NOT EXISTS kb_links (
  topic_id INTEGER NOT NULL,
  platform TEXT NOT NULL,
  kind     TEXT NOT NULL,
  id       TEXT NOT NULL,
  by       TEXT NOT NULL,                    -- ai / human
  removed  INTEGER NOT NULL DEFAULT 0,
  ts       INTEGER NOT NULL,
  note     TEXT,                             -- topic_id = 0（其他值得看的）：为什么值得看
  PRIMARY KEY (topic_id, platform, kind, id)
);
CREATE INDEX IF NOT EXISTS kb_links_ref ON kb_links(platform, kind, id);
-- 方案：relation 是相对 prev_id 那条旧方案；被取代的 status=superseded、留作历史
CREATE TABLE IF NOT EXISTS kb_claims (
  id              INTEGER PRIMARY KEY AUTOINCREMENT,
  topic_id        INTEGER NOT NULL,
  title           TEXT NOT NULL,
  detail          TEXT NOT NULL DEFAULT '',
  basis           TEXT NOT NULL DEFAULT 'extracted',  -- extracted 原文直接说的 / inferred AI 推断的
  relation        TEXT NOT NULL DEFAULT 'new',        -- new / improve / supersede / complement / contradict
  prev_id         INTEGER,
  status          TEXT NOT NULL DEFAULT 'current',    -- current / superseded
  superseded_by   INTEGER,
  valid_from      INTEGER NOT NULL,                   -- 证据里最早的内容时间
  invalid_at      INTEGER,
  evidence        TEXT NOT NULL DEFAULT '[]',         -- [{platform,kind,id,quote,time}]
  support         INTEGER NOT NULL DEFAULT 1,
  last_support_at INTEGER,
  verdict         TEXT,                               -- adopt / reject
  verdict_at      INTEGER,
  run_id          INTEGER,
  ended_run       INTEGER,
  created         INTEGER NOT NULL,
  updated         INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS kb_claims_topic ON kb_claims(topic_id, status, valid_from);
CREATE TABLE IF NOT EXISTS kb_runs (
  id             INTEGER PRIMARY KEY AUTOINCREMENT,
  since          INTEGER NOT NULL,
  until          INTEGER NOT NULL,
  status         TEXT NOT NULL DEFAULT 'running',     -- running / done / failed / stopped
  stage          TEXT NOT NULL DEFAULT 'classify',    -- classify / compile
  done           INTEGER NOT NULL DEFAULT 0,
  total          INTEGER NOT NULL DEFAULT 0,
  model          TEXT NOT NULL DEFAULT '',
  docs           INTEGER NOT NULL DEFAULT 0,
  linked         INTEGER NOT NULL DEFAULT 0,
  claims_new     INTEGER NOT NULL DEFAULT 0,
  claims_changed INTEGER NOT NULL DEFAULT 0,
  dropped        INTEGER NOT NULL DEFAULT 0,
  error          TEXT,
  created        INTEGER NOT NULL,
  finished       INTEGER
);

-- 在做：会话开「AI 跟进」→ 事项 → 在做 → 周报 / 客户交付报告
CREATE TABLE IF NOT EXISTS work_convos (
  platform    TEXT NOT NULL,
  chat_id     TEXT NOT NULL,
  name        TEXT NOT NULL DEFAULT '',
  enabled     INTEGER NOT NULL DEFAULT 0,
  since       INTEGER NOT NULL DEFAULT 0,      -- 从哪一刻起读（0 = 全部）
  cursor      INTEGER NOT NULL DEFAULT 0,      -- 已整理到的消息时间（含）
  roles       TEXT NOT NULL DEFAULT '{}',      -- {成员名: {role: client|colleague, by: ai|human}}
  last_run_at INTEGER,
  last_error  TEXT,
  last_stats  TEXT NOT NULL DEFAULT '{}',      -- {msgs, new, changed, dropped}
  created     INTEGER NOT NULL,
  updated     INTEGER NOT NULL,
  PRIMARY KEY (platform, chat_id)
);
CREATE TABLE IF NOT EXISTS work_projects (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  name    TEXT NOT NULL,
  goal    TEXT NOT NULL DEFAULT '',
  status  TEXT NOT NULL DEFAULT 'active',      -- active / done
  convos  TEXT NOT NULL DEFAULT '[]',          -- [{platform, chat_id}]
  topics  TEXT NOT NULL DEFAULT '[]',          -- 挂着的知识分类 id
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL,
  done_at INTEGER
);
-- 项目个人笔记（CLARITY-R2）：只给自己看，不进同步 / 导出 / 搜索 / MCP / 报告；deleted 有值 = 已删（可撤销）
CREATE TABLE IF NOT EXISTS project_record_refs (
  project_id INTEGER NOT NULL,
  platform TEXT NOT NULL,
  kind TEXT NOT NULL,
  entity_id TEXT NOT NULL,
  created INTEGER NOT NULL,
  PRIMARY KEY(project_id, platform, kind, entity_id)
);
CREATE TABLE IF NOT EXISTS project_notes (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  project_id INTEGER NOT NULL,
  body       TEXT NOT NULL,
  created    INTEGER NOT NULL,
  updated    INTEGER NOT NULL,
  deleted    INTEGER
);
CREATE INDEX IF NOT EXISTS idx_pnote_proj ON project_notes(project_id, deleted, updated);
-- 事项：status 按 kind 取值（need: raised/doing/delivered/accepted/dropped；todo: open/done/dropped；block: open/resolved；decision: noted）
CREATE TABLE IF NOT EXISTS work_items (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  project_id INTEGER,
  platform   TEXT NOT NULL,
  chat_id    TEXT NOT NULL,
  kind       TEXT NOT NULL,
  title      TEXT NOT NULL,
  owner      TEXT NOT NULL DEFAULT '',
  asker      TEXT NOT NULL DEFAULT '',
  due        TEXT,                             -- YYYY-MM-DD
  status     TEXT NOT NULL,
  by         TEXT NOT NULL DEFAULT 'ai',       -- 最后改它的是谁：人改过的 AI 不再改
  dismissed  INTEGER NOT NULL DEFAULT 0,
  created    INTEGER NOT NULL,
  updated    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS work_items_convo ON work_items(platform, chat_id, dismissed);
CREATE INDEX IF NOT EXISTS work_items_project ON work_items(project_id);
CREATE TABLE IF NOT EXISTS work_deliveries (
  item_id INTEGER NOT NULL,
  version INTEGER NOT NULL,
  body TEXT NOT NULL,
  submitted_at INTEGER NOT NULL,
  decision TEXT NOT NULL DEFAULT 'review',
  reviewer TEXT NOT NULL DEFAULT '',
  comment TEXT NOT NULL DEFAULT '',
  reviewed_at INTEGER,
  requirement TEXT NOT NULL DEFAULT '{}',
  checks TEXT NOT NULL DEFAULT '[]',
  piece TEXT,
  PRIMARY KEY(item_id, version)
);
CREATE TABLE IF NOT EXISTS work_events (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id     INTEGER NOT NULL,
  from_status TEXT,
  to_status   TEXT NOT NULL,
  by          TEXT NOT NULL,
  platform    TEXT,
  kind        TEXT,
  ref_id      TEXT,
  quote       TEXT NOT NULL DEFAULT '',
  msg_ts      INTEGER NOT NULL,
  applied     INTEGER NOT NULL DEFAULT 1,      -- 1 = 状态真的改了；0 = AI 想改、等人核对；2 = 人看过的判断、不改状态的便条
  created     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS work_events_item ON work_events(item_id, msg_ts);
CREATE TABLE IF NOT EXISTS work_outputs (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  project_id    INTEGER NOT NULL,
  kind          TEXT NOT NULL,                 -- weekly / client_report
  since         INTEGER NOT NULL,
  until         INTEGER NOT NULL,
  summary       TEXT NOT NULL DEFAULT '',
  body          TEXT NOT NULL DEFAULT '',
  status        TEXT NOT NULL DEFAULT 'draft', -- draft / delivered
  delivered_at  INTEGER,
  delivered_via TEXT,
  meta          TEXT NOT NULL DEFAULT '{}',   -- 出稿：{brief, used, copied}
  created       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS work_outputs_project ON work_outputs(project_id, created);

-- 邮箱 Bot 的每日邮件简报：body = {since, until, accounts, total, counts, awaiting, active, attachments, model?}
CREATE TABLE IF NOT EXISTS mail_briefs (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  created INTEGER NOT NULL,
  since   INTEGER NOT NULL,
  until   INTEGER NOT NULL,
  body    TEXT NOT NULL
);

-- 零件：一条内容按一份拆解配方拆出的小块。出处 = platform/kind/ref_id + at（{para} / 以后 {t0,t1}）+ quote；
-- fields 的列由配方定义；by = human 的是人改过的，重拆不覆盖。归到哪个事物不在这里，等对象层
CREATE TABLE IF NOT EXISTS parts (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  platform TEXT NOT NULL,
  kind     TEXT NOT NULL,
  ref_id   TEXT NOT NULL,
  recipe   TEXT NOT NULL,
  type     TEXT NOT NULL,
  seq      INTEGER NOT NULL,
  at       TEXT NOT NULL DEFAULT '{}',
  quote    TEXT NOT NULL DEFAULT '',
  fields   TEXT NOT NULL DEFAULT '{}',
  text     TEXT NOT NULL DEFAULT '',
  by       TEXT NOT NULL DEFAULT 'ai',
  model    TEXT NOT NULL DEFAULT '',
  created  INTEGER NOT NULL,
  updated  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS parts_src ON parts(platform, kind, ref_id, recipe, seq);

-- 视频底稿：拆镜头的底层产物里要能搜、能问的部分进库——转写稿（各行台词连起来）与视频类型；关键帧与 shots.json 仍在 <数据目录>/shots
CREATE TABLE IF NOT EXISTS video_base (
  platform   TEXT NOT NULL,
  kind       TEXT NOT NULL,
  id         TEXT NOT NULL,
  vkind      TEXT NOT NULL DEFAULT '',
  transcript TEXT NOT NULL DEFAULT '',
  updated    INTEGER NOT NULL,
  PRIMARY KEY (platform, kind, id)
);
-- 统一对象层：对象（topic:<id> / project:<id> / thing:<id>）↔ 关联的原文。由各对象自己的表算出来（objects::ensure），原表不动
CREATE TABLE IF NOT EXISTS obj_links (
  obj      TEXT NOT NULL,
  platform TEXT NOT NULL,
  kind     TEXT NOT NULL,
  id       TEXT NOT NULL,
  by       TEXT NOT NULL,
  ts       INTEGER NOT NULL,
  PRIMARY KEY (obj, platform, kind, id)
);
CREATE INDEX IF NOT EXISTS obj_links_ref ON obj_links(platform, kind, id);
-- 拆镜头队列：wait 排队 / run 在拆 / done / fail；同时拆几个由设置 shotq_par（1~3）定，界面里的执行者按 take 领活
CREATE TABLE IF NOT EXISTS shot_queue (
  platform TEXT NOT NULL,
  kind     TEXT NOT NULL,
  id       TEXT NOT NULL,
  rid      INTEGER NOT NULL,
  title    TEXT NOT NULL DEFAULT '',
  state    TEXT NOT NULL,
  err      TEXT NOT NULL DEFAULT '',
  added    INTEGER NOT NULL,
  updated  INTEGER NOT NULL,
  PRIMARY KEY (platform, kind, id)
);

-- 成品：产出层的统一容器。refs = [{ref, quote, label, at}]；source = work:<work_outputs.id>（在做的出稿补登记）
-- 囤囤鼠 Bot 的对话（bot_chat.rs）：一行一条 OpenAI 格式的消息；pending 不为空 = 这个调用等用户批准
CREATE TABLE IF NOT EXISTS bot_chat (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  role    TEXT NOT NULL,
  body    TEXT NOT NULL,
  pending TEXT,
  created INTEGER NOT NULL
);
-- Bot 调度：会调模型的流程每跑一次一行；Bot 只看卡（摘要 ≤ 600 字），不读过程
CREATE TABLE IF NOT EXISTS bot_tasks (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  kind       TEXT NOT NULL,
  origin     TEXT NOT NULL,
  target     TEXT,
  title      TEXT NOT NULL,
  brief      TEXT,
  status     TEXT NOT NULL,
  summary    TEXT,
  question   TEXT,
  result_ref TEXT,
  tokens     INTEGER NOT NULL DEFAULT 0,
  bot_row    INTEGER,
  created    INTEGER NOT NULL,
  started    INTEGER,
  ended      INTEGER
);
CREATE INDEX IF NOT EXISTS idx_bot_tasks_created ON bot_tasks(created);
CREATE INDEX IF NOT EXISTS idx_bot_tasks_live ON bot_tasks(status, kind, target);
CREATE TABLE IF NOT EXISTS bot_task_modes (kind TEXT PRIMARY KEY, mode TEXT NOT NULL);
-- 定时任务：一句指令 + 每天几个时刻 + 来源（clock = 到点就跑；mcp = 到点查一次外部服务，只有新内容才交给模型）
CREATE TABLE IF NOT EXISTS bot_subs (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  title    TEXT NOT NULL,
  brief    TEXT NOT NULL,
  times    TEXT NOT NULL,
  source   TEXT NOT NULL,
  seen     TEXT NOT NULL DEFAULT '[]',
  on_      INTEGER NOT NULL DEFAULT 1,
  last_run INTEGER NOT NULL DEFAULT 0,
  last     TEXT,
  created  INTEGER NOT NULL
);
-- 删过几条实体（跟删除同一个事务）：数据游标和对象层关联表靠它看出删过，不用把 17 万条再数一遍
CREATE TRIGGER IF NOT EXISTS entities_gone AFTER DELETE ON entities
BEGIN
  INSERT INTO settings (k, v) VALUES ('entities_gone', '1') ON CONFLICT (k) DO UPDATE SET v = CAST(v AS INTEGER) + 1;
END;
-- 删过几条原始记录：接口统计平时只数新进来的，靠它知道该整表重数（api::compute_raw_stats）
CREATE TRIGGER IF NOT EXISTS raw_gone AFTER DELETE ON raw
BEGIN
  INSERT INTO settings (k, v) VALUES ('raw_gone', '1') ON CONFLICT (k) DO UPDATE SET v = CAST(v AS INTEGER) + 1;
END;
-- Only observed viewer counts. Position is on the recording timeline.
CREATE TABLE IF NOT EXISTS live_audience (
  platform TEXT NOT NULL, live_id TEXT NOT NULL, minute INTEGER NOT NULL,
  position INTEGER NOT NULL, viewers INTEGER NOT NULL,
  PRIMARY KEY(platform,live_id,minute)
);
CREATE TRIGGER IF NOT EXISTS live_audience_drop AFTER DELETE ON entities
WHEN OLD.kind='live' BEGIN
  DELETE FROM live_audience WHERE platform=OLD.platform AND live_id=OLD.id;
END;
CREATE TABLE IF NOT EXISTS pieces (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  kind         TEXT NOT NULL,           -- article / xhs / script / storyboard / video / report / other
  title        TEXT NOT NULL DEFAULT '',
  body         TEXT NOT NULL DEFAULT '',
  status       TEXT NOT NULL DEFAULT 'draft',  -- draft / ready / published
  refs         TEXT NOT NULL DEFAULT '[]',
  project_id   INTEGER,
  source       TEXT,
  url          TEXT,
  work         TEXT,                    -- 视频作品的来龙去脉（works.rs）
  media        TEXT,                    -- 发布包的文件 [{file, role, name, bytes}]，文件在 <数据目录>/pieces/<id>/（pieces.rs）
  observe      TEXT,                    -- 发布后观察 {metric, target, days}（NDS 28 observe）
  created      INTEGER NOT NULL,
  updated      INTEGER NOT NULL,
  published_at INTEGER
);
CREATE INDEX IF NOT EXISTS pieces_updated ON pieces(updated);
-- 设备同步按「类型 + 新建时间」认同一篇（carry.rs）：同一秒新建的两篇会被当成一篇、互相覆盖。
-- 新建撞了就顺延到这一类最晚的下一秒；已经撞了的（旧版留下的）把后建的那篇挪开
CREATE TRIGGER IF NOT EXISTS pieces_unique_created AFTER INSERT ON pieces
WHEN EXISTS (SELECT 1 FROM pieces WHERE kind=NEW.kind AND created=NEW.created AND id<>NEW.id)
BEGIN UPDATE pieces SET created=(SELECT max(created)+1 FROM pieces WHERE kind=NEW.kind) WHERE id=NEW.id; END;
UPDATE pieces SET created=(SELECT max(p2.created) FROM pieces p2 WHERE p2.kind=pieces.kind)+id
WHERE EXISTS (SELECT 1 FROM pieces p3 WHERE p3.kind=pieces.kind AND p3.created=pieces.created AND p3.id<pieces.id);
-- 发布后回档（review.rs）：已发的成品认出的是哪条采到的内容（how = url / title / human；none = 人解绑），每天一笔数
-- 平台物料保留源成品版本与图片顺序；解除链接保留发布时的快照。
CREATE TABLE IF NOT EXISTS publication_kits (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  piece_id INTEGER NOT NULL, version INTEGER NOT NULL, source_key TEXT NOT NULL,
  channel TEXT NOT NULL, account TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL,
  media TEXT NOT NULL, url TEXT NOT NULL, posted INTEGER, updated INTEGER NOT NULL, rev INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS publication_draft ON publication_kits(piece_id,source_key,channel) WHERE posted IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS publication_url ON publication_kits(url) WHERE url<>'';
CREATE INDEX IF NOT EXISTS publication_origin ON publication_kits(piece_id);
CREATE TABLE IF NOT EXISTS piece_samples (
  piece_id INTEGER NOT NULL, publication_id INTEGER NOT NULL, day TEXT NOT NULL, at INTEGER NOT NULL, data TEXT NOT NULL,
  PRIMARY KEY(piece_id,publication_id,at)
);
CREATE TABLE IF NOT EXISTS piece_track (
  piece_id INTEGER PRIMARY KEY,
  platform TEXT, kind TEXT, ref_id TEXT,
  how      TEXT NOT NULL,
  at       INTEGER NOT NULL
);
-- 事物（things.rs）：一个工具 / 模型 / 产品 / 作品；别名等你拍板（confirmed = 0）或确认过；拆开过的两个写法记在 thing_splits
CREATE TABLE IF NOT EXISTS things (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  name    TEXT NOT NULL,
  kind    TEXT NOT NULL DEFAULT '',
  state   TEXT NOT NULL,
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL,
  maturity INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS thing_aliases (
  thing_id  INTEGER NOT NULL,
  norm      TEXT NOT NULL,
  alias     TEXT NOT NULL,
  confirmed INTEGER NOT NULL DEFAULT 0,
  by        TEXT NOT NULL,
  created   INTEGER NOT NULL,
  PRIMARY KEY (thing_id, norm)
);
CREATE INDEX IF NOT EXISTS thing_aliases_norm ON thing_aliases(norm);
-- 明确指定的出处独立于重算的 obj_links。仅保存原话的键。
CREATE TABLE IF NOT EXISTS thing_sources (
  thing_id INTEGER NOT NULL,
  platform TEXT NOT NULL,
  kind     TEXT NOT NULL,
  id       TEXT NOT NULL,
  created  INTEGER NOT NULL,
  PRIMARY KEY (thing_id, platform, kind, id)
);
CREATE TABLE IF NOT EXISTS thing_splits (
  a       TEXT NOT NULL,
  b       TEXT NOT NULL,
  created INTEGER NOT NULL,
  PRIMARY KEY (a, b)
);
-- 生成提交（gen.rs）：每镜一份冻结的请求快照；state = proposed / sending / submitted / running / unknown / failed / done / qc_fail / accepted / dropped
CREATE TABLE IF NOT EXISTS gen_jobs (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  piece_id INTEGER NOT NULL,
  shot     INTEGER NOT NULL,
  proposal TEXT NOT NULL,
  state    TEXT NOT NULL,
  request  TEXT NOT NULL,
  req_hash TEXT NOT NULL,
  seconds  REAL NOT NULL,
  task_id  TEXT,
  file     TEXT,
  qc       TEXT,
  error    TEXT,
  created  INTEGER NOT NULL,
  updated  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS gen_jobs_piece ON gen_jobs(piece_id);
CREATE TABLE IF NOT EXISTS piece_stats (
  piece_id INTEGER NOT NULL,
  day      TEXT NOT NULL,
  data     TEXT NOT NULL,
  at       INTEGER NOT NULL,
  PRIMARY KEY (piece_id, day)
);
CREATE TABLE IF NOT EXISTS piece_versions (
  piece_id INTEGER NOT NULL,
  version  INTEGER NOT NULL,
  title    TEXT NOT NULL DEFAULT '',
  body     TEXT NOT NULL,
  by       TEXT NOT NULL,               -- human / agent:<客户端>
  refs     TEXT,                        -- 当时的引用清单（JSON）；NULL = 早先没存
  created  INTEGER NOT NULL,
  PRIMARY KEY (piece_id, version)
);
-- 团队：从官网取回、在本机解开的共享（团队项目 / 团队资料），页面与 MCP 读这里，离线也能看最后一次。
-- data 为空 = 没参与的私密项目（所有者只看到名字与人数），或还没收到钥匙
CREATE TABLE IF NOT EXISTS team_cache (
  team_id    TEXT NOT NULL,
  obj_id     TEXT NOT NULL,
  kind       TEXT NOT NULL,               -- project / topic
  title      TEXT NOT NULL DEFAULT '',
  data       TEXT,
  owner      INTEGER NOT NULL,            -- 负责人（官网的账号编号）；分享人离开后是团队所有者
  sharer     INTEGER NOT NULL DEFAULT 0,  -- 最初分享的人：署名跟着人走
  visibility TEXT NOT NULL,               -- participants / team
  readable   INTEGER NOT NULL DEFAULT 0,
  members    TEXT NOT NULL DEFAULT '[]',  -- [{user, role}]
  count      INTEGER NOT NULL DEFAULT 0,
  ver        INTEGER NOT NULL,
  updated    INTEGER NOT NULL,
  parent     TEXT,                        -- 第二期：并进团队项目的一部分指向那个项目
  base_seq   INTEGER NOT NULL DEFAULT 0,  -- 这一版已并进到第几条改动
  seq        INTEGER NOT NULL DEFAULT 0,  -- 官网上最新一条改动
  ops        TEXT NOT NULL DEFAULT '[]',  -- 还没并进的改动（解开后的）：[{seq, author, created, op}]，界面先按它显示「等确认」
  authority  TEXT NOT NULL DEFAULT 'personal',
  enterprise_meta TEXT NOT NULL DEFAULT '{}',
  scope_project TEXT,                    -- 项目资料的可见范围，与协作 parent 独立
  material_refs TEXT NOT NULL DEFAULT '[]', -- 既有全队资料的项目引用，含解绑版本
  PRIMARY KEY (team_id, obj_id)
);
-- 手机 App：配上的手机，一部一行；钥匙在钥匙串 phone_keys
CREATE TABLE IF NOT EXISTS phone_pairs (
  id        TEXT PRIMARY KEY,
  name      TEXT NOT NULL,
  platform  TEXT NOT NULL,
  model     TEXT,
  app       TEXT NOT NULL,
  paired_at INTEGER NOT NULL,
  seen      INTEGER,
  up_last   INTEGER NOT NULL DEFAULT 0,
  down_next INTEGER NOT NULL DEFAULT 1
);
-- 项目会话：登记的项目、囤囤鼠起的 Claude Code / Codex 会话、会话里的事、要人定的请求
CREATE TABLE IF NOT EXISTS agent_projects (
  id      TEXT PRIMARY KEY,
  name    TEXT NOT NULL,
  dir     TEXT NOT NULL UNIQUE,
  agents  TEXT NOT NULL,
  mode    TEXT NOT NULL DEFAULT 'ask',
  created INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS agent_sessions (
  id      TEXT PRIMARY KEY,
  project TEXT NOT NULL,
  agent   TEXT NOT NULL,
  native  TEXT,
  title   TEXT NOT NULL,
  st      TEXT NOT NULL,
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL,
  last    TEXT NOT NULL DEFAULT '',
  next_ev INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS idx_agent_sessions_updated ON agent_sessions(updated);
CREATE TABLE IF NOT EXISTS agent_events (
  session TEXT NOT NULL,
  id      INTEGER NOT NULL,
  kind    TEXT NOT NULL,
  text    TEXT,
  tool    TEXT,
  cid     TEXT,
  at      INTEGER NOT NULL,
  PRIMARY KEY (session, id)
);
CREATE INDEX IF NOT EXISTS idx_agent_events_me ON agent_events(session, id) WHERE kind = 'me';
CREATE TABLE IF NOT EXISTS agent_asks (
  rid     TEXT PRIMARY KEY,
  session TEXT NOT NULL,
  kind    TEXT NOT NULL,
  body    TEXT NOT NULL,
  created INTEGER NOT NULL,
  result  TEXT,
  by      TEXT
);
CREATE INDEX IF NOT EXISTS idx_agent_asks_open ON agent_asks(session) WHERE result IS NULL;
-- 项目小组（2026-12-21）：一个在做项目一个群。成员默认 = 项目里一天内动过的会话；这里只记人手动加（on=1，可跨项目）和移出（on=0）
CREATE TABLE IF NOT EXISTS crew_members (
  project INTEGER NOT NULL,
  session TEXT NOT NULL,
  on_     INTEGER NOT NULL,
  PRIMARY KEY (project, session)
);
-- sender：me = 人、nuttle = 囤囤鼠的通知、其余是会话 id；to_ids 逗号分隔（空 = 没 @，只记录）；missed 没送到的
CREATE TABLE IF NOT EXISTS crew_msgs (
  id      INTEGER PRIMARY KEY AUTOINCREMENT,
  project INTEGER NOT NULL,
  sender  TEXT NOT NULL,
  to_ids  TEXT NOT NULL DEFAULT '',
  text    TEXT NOT NULL,
  missed  TEXT NOT NULL DEFAULT '',
  at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_crew_msgs ON crew_msgs(project, id);
-- 团队第二期：我共享出去的在做里，团队那边的状态——派给谁、谁点了知悉、交回的结果、出示过的原话、团队里的改动记录（谁做了什么、生效没有）
CREATE TABLE IF NOT EXISTS team_items (
  obj_id    TEXT NOT NULL,
  item_id   INTEGER NOT NULL,
  assignee  INTEGER,
  acks      TEXT NOT NULL DEFAULT '[]',
  hand_back TEXT,
  reveals   TEXT NOT NULL DEFAULT '[]',
  log       TEXT NOT NULL DEFAULT '[]',
  PRIMARY KEY (obj_id, item_id)
);
"#;

/// 建表（幂等）。open() 用它，单测里的内存库也用它
pub fn init_schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(SCHEMA)?;
    crate::find::init_schema(db)?;
    crate::team_sources::init_schema(db)?;
    crate::enterprise::init_schema(db)?;
    crate::bot_memory::init_schema(db)?;
    db.execute_batch(crate::decisions::SCHEMA)?;
    crate::bot_chat::pi::packages::init(db)?;
    crate::bot_chat::pi::methods::init(db)?;
    crate::bot_chat::pi::host::init(db)?;
    crate::agent::pi::init_schema(db)

}

/// Agent 调用记录保留条数：够看「刚才读了什么」，又不会无限长
pub const MCP_CALLS_KEEP: i64 = 500;

/// 一次 MCP 工具调用的记录
pub struct McpCall<'a> {
    pub tool: &'a str,
    pub args: &'a str,
    pub n: Option<i64>,
    pub bytes: i64,
    pub ms: i64,
    pub ok: bool,
    pub err: &'a str,
    /// 谁调的（mcp::Caller）：本机空、云端 AI 为 cloud
    pub caller: &'a str,
}

pub fn log_mcp_call(db: &Connection, c: &McpCall) -> rusqlite::Result<()> {
    crate::usage::hit(&format!("mcp:{}", c.tool));
    db.execute(
        "INSERT INTO mcp_calls (ts, tool, args, n, bytes, ms, ok, err, caller) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![now(), c.tool, c.args, c.n, c.bytes, c.ms, c.ok as i64, c.err, c.caller],
    )?;
    // 每个调用方各留最近 MCP_CALLS_KEEP 次：本机调用多，不把云端 AI 的访问记录挤掉
    db.execute("DELETE FROM mcp_calls WHERE caller = ?2 AND id <= (SELECT MAX(id) FROM mcp_calls WHERE caller = ?2) - ?1", params![MCP_CALLS_KEEP, c.caller])?;
    Ok(())
}

/// 工具返回里「有几条」：顶层是数组就是数组长度；是对象就取第一个数组字段的长度。认不出返回 None
pub fn count_items(text: &str) -> Option<i64> {
    match serde_json::from_str::<Value>(text).ok()? {
        Value::Array(a) => Some(a.len() as i64),
        Value::Object(o) => o.values().find_map(|v| v.as_array()).map(|a| a.len() as i64),
        _ => None,
    }
}

/// 工具在正常结果里报的业务错误：顶层对象带 error 字段
pub fn tool_error(text: &str) -> Option<String> {
    let v: Value = serde_json::from_str(text).ok()?;
    v.get("error").map(|e| e.as_str().map(str::to_string).unwrap_or_else(|| e.to_string()))
}

/// 库文件名。历届旧名按新到旧：databridge.db（2026-09～10），localdata.db（更早）
pub const DB_FILE: &str = "nuttle.db";

/// 异步代码里碰库一律经 `with_db` / `with_reader`：
/// 放阻塞线程，不占异步线程（系统代理与所有接口共用那组线程）。`with_db` 拿全局库锁，只做写入与单行小查询
/// 不是 async fn：async fn 上 #[track_caller] 不生效，慢库锁日志会全记成这一行（12-19 一天一千五百多条看不出是谁）
#[track_caller]
pub fn with_db<T: Send + 'static>(app: &Shared, f: impl FnOnce(&Connection) -> T + Send + 'static) -> impl std::future::Future<Output = T> {
    let a = app.clone();
    let at = std::panic::Location::caller();
    async move { joined(tokio::task::spawn_blocking(move || f(&a.db_at(at))).await) }
}

/// 只读连接：扫表、解析多条正文的读用它，不占全局库锁
pub async fn with_reader<T: Send + 'static>(app: &Shared, f: impl FnOnce(&Connection) -> T + Send + 'static) -> rusqlite::Result<T> {
    let a = app.clone();
    joined(tokio::task::spawn_blocking(move || a.reader().map(|db| f(&db))).await)
}

/// 阻塞线程里 panic 照原样抛回调用方（与原来在异步线程上直接执行一致）
pub(crate) fn joined<T>(r: Result<T, tokio::task::JoinError>) -> T {
    match r {
        Ok(v) => v,
        Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        Err(e) => panic!("后台任务未完成：{e}"),
    }
}

/// 在只读连接上读（全局库锁之外，洞察、知识编译的全量解析要一两秒，原来拿着锁）。
/// 内存库（单测）没有文件可开，退回在锁里读
pub fn read_outside<T>(db: &Mutex<Connection>, f: impl FnOnce(&Connection) -> T) -> T {
    let path = db.lock().unwrap_or_else(|e| e.into_inner()).path().filter(|p| !p.is_empty()).map(PathBuf::from);
    match path.and_then(|p| open_reader(&p).ok()) {
        Some(r) => f(&r),
        None => f(&db.lock().unwrap_or_else(|e| e.into_inner())),
    }
}

/// 数据游标：实体、资源、商品、收藏、映射卡的条数 / 最大 rowid / 最近看到——进了新数据、删了、又被看到都会变。
/// 实体不数条数（每次有写入，只读连接的页缓存就作废，要把整张索引重读一遍），删过几条看触发器 entities_gone 记的数。
/// 取不到就给当前时间（缓存当作已变）
pub fn data_cursor(db: &Connection) -> String {
    db.query_row(
        "SELECT COALESCE((SELECT v FROM settings WHERE k='entities_gone'), '0') || ':' || (SELECT COALESCE(MAX(rowid),0) FROM entities) || ':' || (SELECT COALESCE(MAX(last_seen),0) FROM entities)
           || '/' || (SELECT COUNT(*) FROM resources) || ':' || (SELECT COALESCE(MAX(rowid),0) FROM resources) || ':' || (SELECT COALESCE(MAX(last_seen),0) FROM resources)
           || '/' || (SELECT COUNT(*) || ':' || COALESCE(MAX(last_seen),0) FROM products)
           || '/' || (SELECT COUNT(*) FROM entity_tags) || '/' || (SELECT COUNT(*) || ':' || COALESCE(MAX(rowid),0) FROM mappings)",
        [],
        |r| r.get(0),
    )
    .unwrap_or_else(|_| now().to_string())
}

/// 内置卡里子实体指向父实体的字段（relations.parent.field）：各建一个部分表达式索引，详情按父 id 找子实体走索引。
/// 查询里要写成同样的 `json_extract(data, '$.<字段>')` 才用得上。从卡里读、不手写清单（手写清单漏了直播卡的 live_id，详情要 4 秒）；
/// 字段名要拼进 SQL，只收字母数字下划线
pub fn parent_fields() -> std::collections::BTreeSet<String> {
    crate::registry::all_bundled_cards().iter()
        .filter_map(|c| c["relations"]["parent"]["field"].as_str().map(str::to_string))
        .filter(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect()
}

pub fn open_reader(db_path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.busy_timeout(Duration::from_secs(3))?;
    c.pragma_update(None, "cache_size", -16384)?;
    c.set_prepared_statement_cache_capacity(STMTS);
    watch_slow(&c);
    Ok(c)
}

/// 慢查询：语句 → (几次, 合计毫秒, 最慢毫秒)，从这次启动算
static SLOW_SQL: Mutex<std::collections::BTreeMap<String, (u64, u64, u64)>> = Mutex::new(std::collections::BTreeMap::new());
const SLOW_SQL_MS: u64 = 100;

/// 慢查询自己报上来，不靠人一处处去找（规范 R13）：挂在连接上，以后新加的查询不用登记也在内。
/// 「慢库锁」只看得到占着主库锁的，多数读走只读连接，慢了没有记录。时间从开始取算到取完，含边取边处理的。
/// 第 3 次还慢才写一行日志：刚启动时盘是冷的，好多语句头一次都慢，之后就快了。参数是 ?，不带内容
pub fn watch_slow(c: &Connection) {
    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    c.trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(|e| {
        let TraceEvent::Profile(s, took) = e else { return };
        let ms = took.as_millis() as u64;
        if ms < SLOW_SQL_MS { return }
        let sql = s.sql().split_whitespace().collect::<Vec<_>>().join(" ");
        let mut all = SLOW_SQL.lock().unwrap_or_else(|e| e.into_inner());
        if all.len() >= 200 && !all.contains_key(&sql) { return }
        let x = all.entry(sql.clone()).or_default();
        *x = (x.0 + 1, x.1 + ms, x.2.max(ms));
        let third = x.0 == 3;
        drop(all);
        if third { crate::slog!("[nuttle] 慢查询，第 3 次还要 {ms} 毫秒：{}", sql.chars().take(300).collect::<String>()) }
    }));
}

/// 慢查询单子，合计最久的在前；plan 是现在怎么走的（走哪条索引、是不是整张表翻）
pub fn slow(db: &Connection) -> Vec<Value> {
    let mut all: Vec<_> = SLOW_SQL.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(k, x)| (k.clone(), *x)).collect();
    all.sort_by_key(|(_, x)| std::cmp::Reverse(x.1));
    // PRAGMA 有的一编译就生效，不拿去问
    let plan = |sql: &str| -> rusqlite::Result<Vec<String>> { if sql.starts_with("PRAGMA") { return Ok(vec![]) } db.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?.raw_query().mapped(|r| r.get(3)).collect() };
    all.iter().map(|(sql, (n, sum, max))| json!({ "sql": sql, "n": n, "sum_ms": sum, "max_ms": max, "plan": plan(sql).unwrap_or_default() })).collect()
}

/// 打开库以后才建的索引，全在这张表里：名字、建在哪、只给谁用、取代哪条旧的。以后要加就加一行，改了定义下次启动自己重建（规范 R12）。
/// 「只给谁用」是一个条件，写了它的查询才看得见这条索引：不写条件时，开头几列一样的两条索引 SQLite 分不出哪条省，
/// 别的查询会被带偏（2026-12-26：X 帖子按点赞排改走了只该给标题用的那条，慢一半）。
/// 打开库时建的（SCHEMA、各 init_schema、open）不在这里：那时库小或已经建好，统计由 open 里那句 PRAGMA optimize 补
const LATE: &[[&str; 4]] = &[
    // 表格按发布时间、标题、作者排和筛：不走它要把每条的正文读一遍（全部来源 2.5 万条 0.25 秒），走它 0.03 秒；17.6 万条占 19 MB。条件由 cols 写上
    ["idx_ent_col", "entities(source, data->>'$.create_time', data->>'$.title', data->>'$.author', last_seen)", "source<>''", "idx_ent_sort"],
    // 一个会话里某个时间以后的消息：原来进一条新消息就把这个会话全读一遍（2.9 万条的群 0.22 秒）
    ["idx_msg_chat", "entities(platform, json_extract(data,'$.chat_id'), CAST(json_extract(data,'$.create_time') AS INTEGER))", "kind='message'", "idx_team_source_entity"],
];

fn index_sql([name, on, only, _]: &[&str; 4]) -> String {
    format!("CREATE INDEX {name} ON {on} WHERE {only}")
}

fn index_ready(db: &Connection, x: &[&str; 4]) -> rusqlite::Result<bool> {
    Ok(db.query_row("SELECT sql FROM sqlite_master WHERE name = ?1", [x[0]], |r| r.get::<_, String>(0)).optional()?.is_some_and(|have| have == index_sql(x)))
}

/// 索引和统计在一个事务里：只建不补统计，SQLite 会当它最省，别的查询也改走它（2026-12-26 数据页首屏 40 → 600 毫秒）；
/// 放在一起，早就开着的只读连接也同时看到
fn add_index(db: &Connection, x: &[&str; 4]) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute_batch(&format!("DROP INDEX IF EXISTS {0}; {1}; ANALYZE {0};", x[0], index_sql(x)))?;
    if !x[3].is_empty() {
        tx.execute(&format!("DROP INDEX IF EXISTS {}", x[3]), [])?;
    }
    tx.commit()
}

/// 窗口出来以后在后台建 LATE 里还没有的，建好之前照旧慢一点。要读全部内容：先用只读连接过一遍（冷盘要几秒，不占锁），真建时一条占锁 1 秒多
pub fn late_indexes(app: &App) {
    for x in LATE {
        let made = app
            .reader()
            .and_then(|db| {
                let ready = index_ready(&db, x)?;
                if !ready { db.query_row("SELECT MAX(LENGTH(data)) FROM entities", [], |_| Ok(()))? }
                Ok(ready)
            })
            .and_then(|ready| if ready { Ok(()) } else { add_index(&app.db(), x) });
        if let Err(e) = made { crate::elog!("[nuttle] 索引 {} 没建成，下次启动再建：{e}", x[0]) }
    }
}

/// 借来的只读连接：当 `&Connection` 用，用完自动放回去给下一次读。
/// 每次新开一条都要重读整份表结构（真实库 8~14 ms），全应用 80 多处读都走它
pub struct Reader {
    c: Option<Connection>,
    pool: Arc<Mutex<Vec<Connection>>>,
}

/// 每条连接记住多少条编译好的语句（rows 用）：逐条事项、逐个会话再查一次的地方不用每次重新编译
const STMTS: usize = 64;

/// 闲着最多留几条（每条自带页缓存）
const READERS_IDLE: usize = 4;

impl std::ops::Deref for Reader {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.c.as_ref().expect("只读连接只在放回去时取走")
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let Some(c) = self.c.take() else { return };
        let mut pool = self.pool.lock().unwrap_or_else(|e| e.into_inner());
        // 还开着事务的不留：下一个借到它的会一直读旧数据
        if pool.len() < READERS_IDLE && c.is_autocommit() {
            pool.push(c);
        }
    }
}

/// 每 5 秒把写前日志搬回库文件，用自己的连接、不占全局库锁。
/// 原来写满 4 MB 就由当时拿着锁的那次写入顺手搬，搬完才放锁
pub fn checkpoint_loop(db_path: PathBuf) {
    std::thread::spawn(move || {
        let c = match Connection::open(&db_path) {
            Ok(c) => c,
            Err(e) => return crate::elog!("[nuttle] 写前日志：打不开库，改由写入时顺手搬：{e}"),
        };
        loop {
            let r = c.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()));
            if let Err(e) = &r {
                crate::elog!("[nuttle] 写前日志没搬成，一分钟后再试：{e}");
            }
            std::thread::sleep(Duration::from_secs(if r.is_ok() { 5 } else { 60 }));
        }
    });
}
const LEGACY_DB: &[&str] = &["databridge.db", "localdata.db"];

/// 新库不存在时，把最新一代旧库连同 WAL / SHM 一起改名过来，老数据无缝接上。改名失败不阻断启动
fn adopt_legacy_db(data: &Path) {
    if data.join(DB_FILE).exists() {
        return;
    }
    let Some(old) = LEGACY_DB.iter().find(|n| data.join(n).exists()) else {
        return;
    };
    for suffix in ["", "-wal", "-shm"] {
        let from = data.join(format!("{old}{suffix}"));
        if from.exists() {
            if let Err(e) = std::fs::rename(&from, data.join(format!("{DB_FILE}{suffix}"))) {
                crate::elog!("[nuttle] 旧库 {} 改名失败: {e}", from.display());
            }
        }
    }
}

/// 测试用：离开作用域时删掉临时目录。声明在 `open` 之前，库先关、目录后删（Windows 下开着的库删不掉）
#[cfg(test)]
pub struct TempDir(pub PathBuf);

#[cfg(test)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 测试用：每次跑测试先清掉系统临时目录里 6 小时前留下的 `nuttle*`（一周攒了 393 个、1.9 GB）。
/// 来源：约 20 处测试用进程号起名、没有 TempDir 收尾，测试被中途打断时 TempDir 也来不及删。
/// ponytail: 只清上一轮的，本轮的残留留到下一次跑测试；6 小时内的不动，免得删到别的会话正在跑的测试
#[cfg(test)]
fn sweep_stale_test_dirs() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let cut = std::time::SystemTime::now() - std::time::Duration::from_secs(6 * 3600);
        let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) else { return };
        for e in rd.flatten() {
            let old = e.metadata().and_then(|m| m.modified()).map(|t| t < cut).unwrap_or(false);
            if !old || !e.file_name().to_string_lossy().starts_with("nuttle") { continue }
            let p = e.path();
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
    });
}

pub fn open(data: PathBuf) -> Result<App, Box<dyn std::error::Error>> {
    #[cfg(test)]
    sweep_stale_test_dirs();
    std::fs::create_dir_all(&data)?;
    crate::backup::swap(&data)?;
    adopt_legacy_db(&data);
    let db_path = data.join(DB_FILE);
    let db = Connection::open(&db_path)?;
    watch_slow(&db);
    db.pragma_update(None, "journal_mode", "WAL")?;
    // 每次提交不等落盘（原来 FULL：每写一次等一次盘，真实库所在的盘中位 2 ms、最长 17 ms，全在库锁里）。
    // WAL 下库文件不会因此损坏，断电最多丢最后几秒（用户 2026-12-22 定：可以接受）。
    // 搬写前日志交给 checkpoint_loop，写入时顺手搬只作兜底（32 MB）
    db.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA cache_size=-65536; PRAGMA wal_autocheckpoint=8000;")?;
    db.set_prepared_statement_cache_capacity(STMTS);
    init_schema(&db)?;
    // 老用户以前是写死在插件里只采微信，迁过来时把它种进平台表，行为不变
    // Nuttle 起，跨境三层数据源开箱即用：平台前台、卖家后台、已付费的工具网页。
    // 老库升级同样补种；用户在控制台关掉的不会被重新打开（INSERT OR IGNORE）。
    // 幂等加列：老库升级用，新库无操作
    for sql in [
        "ALTER TABLE mappings ADD COLUMN kind TEXT",
        // DeepSeek 官方价算出的美元（按每次调用的高峰 / 非高峰），认不出价的为 0
        "ALTER TABLE llm_usage ADD COLUMN cost REAL NOT NULL DEFAULT 0",
        "ALTER TABLE products ADD COLUMN short_title TEXT",
        "ALTER TABLE products ADD COLUMN cumulative_sales INTEGER",
        "ALTER TABLE products ADD COLUMN stock INTEGER",
        "ALTER TABLE products ADD COLUMN source TEXT",
        // 映射市场：卡的版本、来源、实体类型、域名匹配，以及运行时记账
        "ALTER TABLE mappings ADD COLUMN version TEXT",
        "ALTER TABLE mappings ADD COLUMN origin TEXT",
        "ALTER TABLE mappings ADD COLUMN entity TEXT",
        "ALTER TABLE mappings ADD COLUMN host TEXT",
        "ALTER TABLE mappings ADD COLUMN status TEXT",
        "ALTER TABLE mappings ADD COLUMN hits INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE mappings ADD COLUMN produced INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE mappings ADD COLUMN last_hit INTEGER",
        "ALTER TABLE pieces ADD COLUMN work TEXT",
        "ALTER TABLE pieces ADD COLUMN media TEXT",
        // 能力成熟度：0 不是能力 / 1 产品化 / 2 有可复用代码 / 3 做过一次 / 4 只调研过
        "ALTER TABLE things ADD COLUMN maturity INTEGER NOT NULL DEFAULT 0",
        // 团队第二期：第一期建过 team_cache 的库补上这几列
        "ALTER TABLE team_cache ADD COLUMN parent TEXT",
        "ALTER TABLE team_cache ADD COLUMN base_seq INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE team_cache ADD COLUMN seq INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE team_cache ADD COLUMN ops TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE team_cache ADD COLUMN authority TEXT NOT NULL DEFAULT 'personal'",
        "ALTER TABLE team_cache ADD COLUMN enterprise_meta TEXT NOT NULL DEFAULT '{}'",
        "ALTER TABLE team_cache ADD COLUMN scope_project TEXT",
        "ALTER TABLE team_cache ADD COLUMN material_refs TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE mappings ADD COLUMN zero_streak INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE raw ADD COLUMN bytes INTEGER",
        // 洞察结果分轻重
        "ALTER TABLE insight_jobs ADD COLUMN headline TEXT",
        "ALTER TABLE insight_items ADD COLUMN level TEXT",
        "ALTER TABLE insight_items ADD COLUMN tag TEXT",
        // 印证度：{platforms, people, against}，交回时由核对通过的原话算出
        "ALTER TABLE insight_items ADD COLUMN support TEXT",
        // 采到次数：注意力信号之一；老数据从 1 起
        "ALTER TABLE entities ADD COLUMN seen_count INTEGER NOT NULL DEFAULT 1",
        // registry 仓库改名：改名前存下的地址换成新名字
        "UPDATE settings SET v = REPLACE(v, '/databridge-registry/', '/nuttle-registry/') WHERE k = 'registry_url'",
        // 清孤儿：「关注的接口」早已不生效（扩展一直全存）、平台包回滚没有入口；连同旧版留下的设置一起删
        "DROP TABLE IF EXISTS watches",
        "DELETE FROM settings WHERE k LIKE 'pack_backup:%' OR k IN ('mode', 'platforms_seeded', 'wechat_local_synced')",
        // 标签只留收藏。「需求池 / 待核实 / 忽略」和标签集、Agent 可写的标签一起删
        "DELETE FROM entity_tags WHERE tag <> '收藏'",
        "DROP TABLE IF EXISTS tags",
        "DELETE FROM settings WHERE k IN ('tags_seeded', 'agent_tags')",
        // 微信「收藏」有了自己的开关，沿用原来总开关的状态
        "INSERT OR IGNORE INTO settings (k, v) SELECT 'wechat_fav_enabled', v FROM settings WHERE k = 'wechat_local_enabled'",
        // 推送地址可以「关注的有新内容就推」
        "ALTER TABLE push_targets ADD COLUMN follows INTEGER NOT NULL DEFAULT 0",
        // 「新采集的内容」也成为可关的一项（以前总是推）
        "ALTER TABLE push_targets ADD COLUMN contents INTEGER NOT NULL DEFAULT 1",
        // 反馈的处理状态与回复
        "ALTER TABLE feedback ADD COLUMN server_status TEXT",
        "ALTER TABLE feedback ADD COLUMN reply TEXT",
        "ALTER TABLE feedback ADD COLUMN replied_at INTEGER",
        "ALTER TABLE feedback ADD COLUMN reply_seen INTEGER NOT NULL DEFAULT 0",
        // 在做挂知识分类、出稿的依据与抄原话检查
        "ALTER TABLE work_projects ADD COLUMN topics TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE work_outputs ADD COLUMN meta TEXT NOT NULL DEFAULT '{}'",
        // 简报条目的来源；「其他值得看的」那句话
        "ALTER TABLE insight_items ADD COLUMN src TEXT",
        "ALTER TABLE kb_links ADD COLUMN note TEXT",
        // 访问记录：谁调的，本机空
        "ALTER TABLE mcp_calls ADD COLUMN caller TEXT NOT NULL DEFAULT ''",
        // 项目会话换模型与思考强度：空 = 那家的默认
        "ALTER TABLE agent_sessions ADD COLUMN model TEXT",
        "ALTER TABLE agent_sessions ADD COLUMN effort TEXT",
        // 群聊跟进看板：需求的类别（新增 / 修复 / 优化 / 调整，AI 先填、人可改）；人登记的来源（电话 / 会议 / 群聊 / 其他）
        "ALTER TABLE work_items ADD COLUMN cat TEXT",
        "ALTER TABLE work_items ADD COLUMN via TEXT",
        "ALTER TABLE work_items ADD COLUMN criteria TEXT NOT NULL DEFAULT ''",
        // 事项依赖（2026-12-20 项目小组）：逗号分隔的上游事项 id；上游都交付后囤囤鼠自动叫认领下游的会话开工
        "ALTER TABLE work_items ADD COLUMN deps TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE work_deliveries ADD COLUMN requirement TEXT NOT NULL DEFAULT '{}'",
        // 逐项验收（NDS 28 review / fix）：验收条件每行一项，各自的回执、首检、是否沿用上一版
        "ALTER TABLE work_deliveries ADD COLUMN checks TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE work_deliveries ADD COLUMN piece TEXT",
        // 成品的观察计划（NDS 28 observe）：{metric, target, days}，窗口从发布当天起
        "ALTER TABLE pieces ADD COLUMN observe TEXT",
        // 同批：AI 没生效的判断，人看过的记 applied=2（原来靠「比人最后一次改动晚」判断）。老库只迁一次：早于人最后一次改动的算看过
        "UPDATE work_events SET applied=2 WHERE by='ai' AND applied=0 AND created < (SELECT updated FROM work_items WHERE id=work_events.item_id) AND NOT EXISTS (SELECT 1 FROM settings WHERE k='work_pend_v2')",
        "INSERT OR IGNORE INTO settings (k, v) VALUES ('work_pend_v2', '1')",
        // 你的 AI 在会话里真把状态改了的那几笔，早先也记成 2，周报、简报、项目时间线都把它们漏了；便条（前后状态一样）不动
        "UPDATE work_events SET applied=1 WHERE by='agent' AND applied=2 AND from_status<>to_status",
        // 它登记的那一笔早先记成人记的，事项卡上写成「你补充」
        "UPDATE work_events SET by='agent' WHERE by='human' AND kind='note' AND from_status IS NULL AND quote LIKE '% 在 AI 会话里登记'",
        // 记录直播时程序被关掉，那场会一直写着「记录中」；刚打开时没有哪场在记录
        "UPDATE entities SET data=json_set(data,'$.recording',json('false')) WHERE platform IN ('weixin','douyin','wechat-miniapp') AND kind='live' AND json_extract(data,'$.recording')=1",
        // 同一件事连着登记了两次（隔几秒到几十秒，标题一字不差）：后一条收进已忽略。现在登记时就认得出（work.rs register）
        "UPDATE work_items SET dismissed=1 WHERE dismissed=0 AND status IN ('raised','open') AND EXISTS (SELECT 1 FROM work_items a WHERE a.id<work_items.id AND a.dismissed=0 AND a.project_id=work_items.project_id AND a.kind=work_items.kind AND a.title=work_items.title AND a.status=work_items.status AND work_items.created-a.created BETWEEN 0 AND 600)",
        // 会话标题原来只留第一句话的前 30 个字，宽的地方也写成半句：按第一句话补到 80 个字
        "UPDATE agent_sessions SET title=CASE WHEN length(f.x)>80 THEN substr(f.x,1,80)||'…' ELSE f.x END
           FROM (SELECT session, MIN(id), trim(replace(replace(CASE WHEN instr(text,'[[img:')>0 THEN substr(text,1,instr(text,'[[img:')-1) ELSE text END,char(13),''),char(10),' ')) x
                 FROM agent_events WHERE kind='me' AND session IN (SELECT id FROM agent_sessions WHERE length(title)=31 AND title LIKE '%…') GROUP BY session) f
           WHERE f.session=agent_sessions.id AND length(title)=31 AND title LIKE '%…' AND substr(f.x,1,30)=replace(substr(title,1,30),char(10),' ')",
        // 项目合并：「目录 + AI」是挂在项目下的开发连接器，一个项目可接多个目录
        "ALTER TABLE agent_projects ADD COLUMN project_id INTEGER",
        // 先留字段、不显示：半路加的需求、金额（「这次不做」）
        "ALTER TABLE work_items ADD COLUMN late INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE work_items ADD COLUMN amount REAL",
        // 会话是为哪张卡片干的
        "ALTER TABLE agent_sessions ADD COLUMN item_id INTEGER",
        // 知识页重做：看板标完成时顺手记的花了多久（人天，0 = 不记）；评估转成的项目
        "ALTER TABLE work_items ADD COLUMN spent REAL",
        "ALTER TABLE pieces ADD COLUMN assess_id INTEGER",
        // 看板同一列里人拖出来的顺序：有就按它排，没有照原来的自动排序
        "ALTER TABLE work_items ADD COLUMN rank REAL",
        // 版本也存引用清单：AI 重写换掉 refs 后恢复旧版，正文里的出处才对得上（N03 实测，NULL = 早先没存）
        "ALTER TABLE piece_versions ADD COLUMN refs TEXT",
        // 一个身份一个空间：企业身份下从对话里派的任务记上那个身份；NULL = 个人的（含历史记录与一切自动任务）
        "ALTER TABLE bot_tasks ADD COLUMN ns TEXT",
        // 定时任务也按身份分：企业身份下建的记上那个身份；NULL = 个人的
        "ALTER TABLE bot_subs ADD COLUMN ns TEXT",
        // 定时任务只在这几天跑（[1,5]，周一 = 1；空 = 每天）；会话是哪个定时任务开的
        "ALTER TABLE bot_subs ADD COLUMN days TEXT NOT NULL DEFAULT '[]'",
        "ALTER TABLE agent_sessions ADD COLUMN sub INTEGER",
        // 项目关联直播间（按平台 + 主播，[{platform, author}]）
        "ALTER TABLE work_projects ADD COLUMN lives TEXT NOT NULL DEFAULT '[]'",
        // 团队事项派给了谁的哪个 AI、在跑没有（任务 133 第 4 步，{by, agent, st, at}）
        "ALTER TABLE team_items ADD COLUMN ai TEXT",
        // Pi 任务是否经内置表格报告脚本成功出过四份产物：只有这样的任务能「保存表格报告模板」
        "ALTER TABLE bot_pi_runs ADD COLUMN table_ok INTEGER NOT NULL DEFAULT 0",
    ] {
        let _ = db.execute(sql, []);
    }
    // 老的目录项目各自成一个项目（只迁还没挂上的）
    let loose: Vec<(String, String, i64)> = db
        .prepare("SELECT id, name, created FROM agent_projects WHERE project_id IS NULL")
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default();
    for (id, name, created) in loose {
        db.execute("INSERT INTO work_projects (name, created, updated) VALUES (?1, ?2, ?2)", rusqlite::params![name, created])?;
        db.execute("UPDATE agent_projects SET project_id=?1 WHERE id=?2", rusqlite::params![db.last_insert_rowid(), id])?;
    }
    // 控制台每 3 秒按接口统计条数与最大包，以前 LENGTH(body) 每次要读完全部原始正文（几十 MB）并一直占着库锁。
    // 老库一次性补上字节数；统计走只含这几列的索引，不碰正文
    // 只补一次（原来每次启动都整表扫一遍 bytes——它排在正文后面，要把 390 MB 的溢出页走一遍）
    if setting(&db, "raw_bytes_filled", "") != "1" {
        db.execute("UPDATE raw SET bytes = LENGTH(CAST(body AS BLOB)) WHERE bytes IS NULL", [])?;
        set_setting(&db, "raw_bytes_filled", "1")?;
    }
    db.execute("CREATE INDEX IF NOT EXISTS idx_raw_stats ON raw(host, path, ts, bytes)", [])?;
    // 以前入库的话题标记去掉一次（新的入库时就去，见 upsert_entities）
    if setting(&db, "stale_recounted", "") != "1" {
        // 没有评论的页面早先也算提取失败，攒够 3 次就把好的卡标成失效；判断改了，重新记一次
        db.execute("UPDATE mappings SET status='ok', zero_streak=0 WHERE status='stale'", [])?;
        set_setting(&db, "stale_recounted", "1")?;
    }
    if setting(&db, "topic_marks_cleaned", "") != "1" {
        db.execute("UPDATE entities SET data=replace(data, ?1, '') WHERE platform IN ('xiaohongshu','weixin') AND kind IN ('note','video') AND instr(data, ?1)>0", [TOPIC_MARK])?;
        set_setting(&db, "topic_marks_cleaned", "1")?;
    }
    // （性能与数据访问规范 R4）：常用查询走索引不回表、不碰正文——
    // 数据页按来源分页与计数、按天统计；看过之后新增、月度回顾按 first_seen；资源按类型 / 标题；原始记录最近几条（state）只读索引；
    // 详情按父 id 找子实体（内置卡用到的 5 个父字段，部分表达式索引）
    for sql in [
        "CREATE INDEX IF NOT EXISTS idx_ent_src ON entities(source, last_seen, first_seen, platform, kind)",
        "DROP INDEX IF EXISTS idx_ent_source",
        "CREATE INDEX IF NOT EXISTS idx_ent_first ON entities(first_seen)",
        "CREATE INDEX IF NOT EXISTS idx_res_kind ON resources(kind, first_seen)",
        "CREATE INDEX IF NOT EXISTS idx_res_title ON resources(plugin, title)",
        "CREATE INDEX IF NOT EXISTS idx_res_pk ON resources(plugin, kind)",
        "CREATE INDEX IF NOT EXISTS idx_raw_tsc ON raw(ts, host, path, source, bytes)",
        "DROP INDEX IF EXISTS idx_raw_ts",
        // 数据游标（data_cursor）每几秒取一次最近看到的时间：没有这条要翻完整张索引（22 万条 65~120 ms）
        "CREATE INDEX IF NOT EXISTS idx_ent_last ON entities(last_seen)",
        // (平台, 类型) 就是 idx_ent_time 的前两列，重复的一条
        "DROP INDEX IF EXISTS idx_ent_kind",
    ] {
        db.execute(sql, [])?;
    }
    for f in parent_fields() {
        db.execute(&format!("CREATE INDEX IF NOT EXISTS idx_ent_p_{f} ON entities(platform, kind, json_extract(data, '$.{f}')) WHERE json_extract(data, '$.{f}') IS NOT NULL"), [])?;
    }
    // 详情「也出现在」按链接前缀找同一条（links::also）
    db.execute("CREATE INDEX IF NOT EXISTS idx_ent_url ON entities(json_extract(data, '$.url')) WHERE json_extract(data, '$.url') IS NOT NULL", [])?;
    // 库从没 ANALYZE 过时查询计划只能猜（审查里 resource_ids 就选错了索引）：限量取样，几毫秒
    db.execute_batch("PRAGMA analysis_limit=400; PRAGMA optimize=0x10002;")?;
    migrate_records(&db)?;
    // 微信收藏正文曾存成 <favitem> XML：原地修一次
    match crate::wechat_local::fix_favorites(&db) {
        Ok(n) if n > 0 => crate::slog!("[nuttle] 修正了 {n} 条微信收藏的标题与正文"),
        Ok(_) => {}
        Err(e) => crate::elog!("[nuttle] 修正微信收藏失败：{e}"),
    }
    // 平台和映射卡从内置的市场快照种入（registry/），不再写死在代码里
    let seeded = crate::registry::seed(&db)?;
    if !seeded.is_empty() {
        // 新卡对历史原始包重跑一遍，装上就能看到实体，不用重新浏览。先记下，窗口出来以后在后台跑（reparse_due）：
        // 原来在这里跑完才开窗口，更新换了卡以后第一次打开要干等（真实库 25 秒）
        crate::slog!("[nuttle] 从内置映射市场种入 {} 张映射卡，稍后在后台重跑历史记录", seeded.len());
        let mut due: Vec<String> = serde_json::from_str(&setting(&db, "reparse_due", "[]")).unwrap_or_default();
        due.extend(seeded);
        set_setting(&db, "reparse_due", &json!(due).to_string())?;
    }
    crate::imgcache::init(&data);
    crate::registry::drop_stale_recipes(&data);
    Ok(App {
        db: Mutex::new(db),
        readers: Default::default(),
        exports: data.join("exports"),
        covers: data.join("covers"),
        backups: data.join("backups"),
        db_path,
        data,
        last_config: AtomicI64::new(0),
        last_ingest: AtomicI64::new(0),
        ext_scripts: AtomicI64::new(-1),
        ext_err: Mutex::new(String::new()),
        tabs: Mutex::new(Value::Array(vec![])),
        ext_ver: Mutex::new((String::new(), 0)),
        proxy: Mutex::new(json!({})),
    })
}

/// 老的 records 表并入 entities：市场卡产出的按卡的平台 / 实体类型归位，其余记 local；并完删表
fn migrate_records(db: &Connection) -> rusqlite::Result<()> {
    let has: i64 = db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='records'", [], |r| r.get(0))?;
    if has == 0 {
        return Ok(());
    }
    let maps = mapping_list(db)?;
    let sources: Vec<String> = db
        .prepare("SELECT DISTINCT source FROM records")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for src in sources {
        let (platform, kind, card, version) = maps
            .iter()
            .find(|m| m.get("pattern").and_then(Value::as_str) == Some(src.as_str()))
            .map(|m| {
                let (p, e, c, v) = mapping_meta(m);
                (p, if e.is_empty() { src.clone() } else { e }, c, v)
            })
            .unwrap_or_else(|| ("local".into(), src.clone(), String::new(), String::new()));
        db.execute(
            "INSERT OR IGNORE INTO entities (platform,kind,id,source,data,card,card_version,first_seen,last_seen) \
             SELECT ?1, ?2, rid, source, fields, NULLIF(?4,''), NULLIF(?5,''), first_seen, last_seen FROM records WHERE source=?3",
            params![platform, kind, src, card, version],
        )?;
    }
    db.execute("DROP TABLE records", [])?;
    Ok(())
}

/// 要等一会儿的活（等锁、翻目录）：正好在 tokio 工作线程上的话，先把这条线程上的其它任务交出去
pub fn give_way<T>(f: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(f),
        _ => f(),
    }
}

impl App {
    /// 锁中毒只可能是别的线程 panic 了，数据本身没问题，继续用。
    /// 锁被占着、又是在 tokio 工作线程上取的（异步函数里直接 `app.db()`，规范 R1 不许但存量两百多处，自检）：
    /// 用 block_in_place 等，把这条工作线程上的其它任务交出去，别让一次长占锁把网页接口、手机连接一起卡住。
    /// 不用等的时候和原来一样直接拿到。ponytail: 只兜住「等锁」，拿到锁后的查询仍在工作线程上跑——慢查询照 R1 放进 with_db
    #[track_caller]
    pub fn db(&self) -> Db<'_> {
        self.db_at(std::panic::Location::caller())
    }

    fn db_at(&self, at: &'static std::panic::Location<'static>) -> Db<'_> {
        let g = match self.db.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                // 同一条线程已经拿着库锁又来拿：std 的锁不可重入，等下去就是自己等自己、整个应用卡死（实测）。
                // 直接报错带位置，这个任务失败、外层的锁随之放掉，应用不卡
                if HELD.with(|h| h.get()) {
                    panic!("库锁重入（同一线程已经拿着库锁）：{}:{}", at.file(), at.line());
                }
                give_way(|| self.db.lock().unwrap_or_else(|e| e.into_inner()))
            }
        };
        HELD.with(|h| h.set(true));
        *HOLDER.lock().unwrap_or_else(|e| e.into_inner()) = Some((at, std::time::Instant::now()));
        watch_holder();
        Db { g, since: std::time::Instant::now(), at }
    }

}

/// `App::db()` 拿到的库锁：用起来同 MutexGuard；放锁时持有超过 SLOW_MS 记一行「慢库锁」（调用位置 + 线程名），
/// 找出 R1 那两百多处里真慢、该放进 with_db 的（先计时、只改真慢的）。同一位置一分钟只记一次
pub struct Db<'a> {
    g: std::sync::MutexGuard<'a, Connection>,
    since: std::time::Instant,
    at: &'static std::panic::Location<'static>,
}

const SLOW_MS: u128 = 50;

thread_local! {
    /// 这条线程现在拿着库锁（Db 建时置上、放时清掉）
    static HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 现在拿着库锁的调用位置与起始时刻。放锁时才记「慢库锁」，一直不放的那次反而没有记录——由 watch_holder 补上
static HOLDER: std::sync::Mutex<Option<(&'static std::panic::Location<'static>, std::time::Instant)>> = std::sync::Mutex::new(None);

/// 库锁被同一处占了 10 秒以上还没放：记一行带位置的日志（同一次占用只记一次）。应用卡住时看这一行就知道是谁
fn watch_holder() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new().name("db-watch".into()).spawn(|| {
            let mut told = None;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(5));
                let h = *HOLDER.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((at, since)) = h.filter(|(_, since)| since.elapsed().as_secs() >= 10 && told != Some(*since)) {
                    told = Some(since);
                    crate::slog!("[nuttle] 库锁一直没放：已占 {}s {}:{}", since.elapsed().as_secs(), at.file(), at.line());
                }
            }
        });
    });
}

impl std::ops::Deref for Db<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.g
    }
}

impl std::ops::DerefMut for Db<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.g
    }
}

impl Drop for Db<'_> {
    fn drop(&mut self) {
        HELD.with(|h| h.set(false));
        *HOLDER.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let ms = self.since.elapsed().as_millis();
        if ms < SLOW_MS {
            return;
        }
        static LAST: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>>> = std::sync::LazyLock::new(Default::default);
        let at = format!("{}:{}", self.at.file(), self.at.line());
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.get(&at).is_some_and(|t| t.elapsed().as_secs() < 60) {
            return;
        }
        last.insert(at.clone(), std::time::Instant::now());
        let th = std::thread::current();
        crate::slog!("[nuttle] 慢库锁 {ms}ms {at} 线程={}", th.name().unwrap_or("?"));
    }
}

impl App {
    /// 只读连接：整表扫描的只读查询（搜原始数据、统计）走它，不占全局库锁（WAL 下也不挡写）。
    /// 全局锁里跑整表 LIKE 会把首页轮询、后台任务全挡住。用完放回去，下次接着用
    pub fn reader(&self) -> rusqlite::Result<Reader> {
        let idle = self.readers.lock().unwrap_or_else(|e| e.into_inner()).pop();
        let c = match idle {
            Some(c) => c,
            None => open_reader(&self.db_path)?,
        };
        Ok(Reader { c: Some(c), pool: self.readers.clone() })
    }

    /// 只读：优先只读连接，打不开才拿全局库锁。f 里写库会报「只读」
    #[track_caller]
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> T) -> T {
        match self.reader() {
            Ok(r) => f(&r),
            Err(_) => f(&self.db()),
        }
    }

    /// 不等锁：库被长任务占着时返回 None，调用方沿用旧值（代理在 tokio 线程上用，不能卡住全机网页）
    #[track_caller]
    pub fn try_db(&self) -> Option<Db<'_>> {
        let at = std::panic::Location::caller();
        let g = match self.db.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        HELD.with(|h| h.set(true));
        Some(Db { g, since: std::time::Instant::now(), at })
    }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 本地今天 0 点。首页、平台页、数据页的「近 14 天」都从 `today_start() - 13 天` 起按 86400 秒切
pub fn today_start() -> i64 {
    chrono::Local::now().date_naive().and_hms_opt(0, 0, 0).and_then(|d| d.and_local_timezone(chrono::Local).single()).map(|d| d.timestamp()).unwrap_or(0)
}

pub fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

// ---------------------------------------------------------------------------
// 查询小工具
// ---------------------------------------------------------------------------

fn cell(r: &Row, i: usize) -> Value {
    match r.get_ref(i) {
        Ok(ValueRef::Integer(v)) => json!(v),
        Ok(ValueRef::Real(v)) => json!(v),
        Ok(ValueRef::Text(t)) => json!(String::from_utf8_lossy(t)),
        Ok(ValueRef::Blob(b)) => json!(String::from_utf8_lossy(b)),
        _ => Value::Null,
    }
}

/// 查询结果转 [{列名: 值}]，对应 sniff.py 的 rows()
pub fn rows<P: Params>(db: &Connection, sql: &str, p: P) -> rusqlite::Result<Vec<Obj>> {
    let mut st = db.prepare_cached(sql)?;
    let names: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
    let out = st
        .query_map(p, |r| Ok(names.iter().enumerate().map(|(i, n)| (n.clone(), cell(r, i))).collect()))?
        .collect();
    out
}

pub fn count<P: Params>(db: &Connection, sql: &str, p: P) -> rusqlite::Result<i64> {
    db.query_row(sql, p, |r| r.get::<_, Option<i64>>(0)).map(|v| v.unwrap_or(0))
}

/// LIKE 的 % 和 _ 要转义：接口路径里的下划线是字面量，不转义会误伤路径相近的接口
pub fn like(s: &str) -> String {
    format!("%{}%", s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
}

/// 一批采集记录入库（插件 POST /ingest 与系统代理共用）：存原始记录，再按映射卡提取。返回存了几条
pub fn ingest_batch(db: &Connection, batch: &[Value]) -> rusqlite::Result<usize> {
    let tx = db.unchecked_transaction()?;
    let saved = ingest_rows(&tx, batch)?;
    tx.commit()?;
    Ok(saved)
}

/// ingest_batch 的本体，不开事务：调用方已在事务 / SAVEPOINT 里时用（微信聊天记录重算）
pub fn ingest_rows(tx: &Connection, batch: &[Value]) -> rusqlite::Result<usize> {
    let mut saved = 0;
    for rec in batch {
        let body = match &rec["body"] {
            Value::Null => continue,
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let url = rec["url"].as_str().unwrap_or("");
        let (host, path) = split_url(url);
        let ts = rec["ts"].as_i64().filter(|t| *t != 0).unwrap_or_else(now);
        let source = rec["source"].as_str().unwrap_or("unknown");
        // 去重查询都带上 host：能走 idx_raw_stats(host,path,ts) 按时间收窄。只按 path 时高频接口（20 多万行）一次要 2 秒，且在库锁里。
        // 先比字节数（在同一个索引里）：长度不同的不用读正文（大接口一条要读几十 KB 到几 MB 的溢出页）
        // 页面内嵌数据浏览器插件和本机代理都会抠一份：10 分钟内同地址同内容只存一次
        if source == "dom" {
            let dup: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM raw WHERE host=?5 AND path=?1 AND url=?2 AND ts>=?3 AND bytes=?6 AND body=?4)",
                    params![path, url, ts - 600, body, host, body.len() as i64],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            if dup {
                continue;
            }
        }
        // 浏览器开着系统代理时，同一个接口响应扩展和代理各收一份：60 秒内另一条通道收过同地址同内容就不再存。
        // 只比对扩展 ↔ 代理两条通道；同一通道的重复（页面轮询）照旧
        if source == "extension" || source == "proxy" {
            let other = if source == "extension" { "proxy" } else { "extension" };
            let dup: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM raw WHERE host=?7 AND path=?1 AND url=?2 AND source=?3 AND ts BETWEEN ?4 AND ?5 AND bytes=?8 AND body=?6)",
                    params![path, url, other, ts - 60, ts + 60, body, host, body.len() as i64],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            if dup {
                continue;
            }
        }
        // 同一接口 10 分钟内一模一样的内容（埋点、心跳、配置轮询）：原始记录不再重复存，下面的提取照常（实体的最后看到、采到次数不变）。
        // 自检：小红书配置接口存了 22.9 万份（只有 288 种内容）、性能埋点 18.9 万份（2 种），原始表 97% 是这类重复
        let repeat: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM raw WHERE host=?1 AND path=?2 AND ts>=?3 AND bytes=?5 AND body=?4)",
                params![host, path, ts - 600, body, body.len() as i64],
                |r| r.get(0),
            )
            .unwrap_or(false);
        if !repeat {
            tx.execute(
                "INSERT INTO raw (ts,source,host,path,url,body,bytes) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![ts, source, host, path, url, body, body.len() as i64],
            )?;
            saved += 1;
            // 有效活跃：浏览时采到的才算，后台自己同步进来的不算
            if !matches!(source, "wechat-local" | "wechat-chat" | "mail" | "feishu" | "files" | "sync") {
                crate::usage::used();
            }
        }
        if let Ok(data) = serde_json::from_str::<Value>(&body) {
            let hit = extract_q(&tx, &host, &path, url.split_once('?').map_or("", |(_, q)| q), &data);
            // 多设备同步进来的（source = sync）按它原来的采集时间入库：别的电脑上的旧版不能盖掉本机的新版。
            // 也不触发封面预取（导入大量历史时那些链接多半过期了）
            let seen = (source == "sync").then_some(ts);
            if let Err(e) = store_at(&tx, &hit, seen).and_then(|_| feishu_doc(&tx, &host, &path, &data, seen)) {
                // 不静默吞：原始记录已存，可事后 reparse 补
                crate::elog!("[nuttle] 入库失败 {path}（原始记录已存，可事后 reparse）: {e}");
            }
        }
    }
    Ok(saved)
}

/// host 落在哪个开启的平台下（多个命中取最具体的；与插件 background.js 的 platformOf 同一规则）
pub fn platform_of(enabled: &[String], host: &str) -> Option<String> {
    let host = host.to_ascii_lowercase();
    enabled
        .iter()
        .filter(|p| match p.strip_prefix("*.") {
            Some(base) => host == base || host.ends_with(&format!(".{base}")),
            None => host == p.as_str(),
        })
        .max_by_key(|p| p.len())
        .cloned()
}

/// 这个地址要不要采（与插件 background.js 的 wanted 同一套规则）：没暂停、落在开启的平台、接口没被关掉
pub fn capture_wanted(db: &Connection, url: &str) -> bool {
    if setting(db, "paused", "0") == "1" {
        return false;
    }
    let (host, path) = split_url(url);
    let enabled = enabled_hosts(db).unwrap_or_default();
    platform_of(&enabled, &host).is_some() && !muted_keys(db).unwrap_or_default().contains(&format!("{host}{path}"))
}

pub fn split_url(url: &str) -> (String, String) {
    let Some((scheme, rest)) = url.split_once("://") else {
        return (String::new(), url.to_string());
    };
    if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_lowercase()) {
        return (String::new(), url.to_string());
    }
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let (host, path) = rest[..end].split_at(rest[..end].find('/').unwrap_or(end));
    let path = if path.is_empty() { "/" } else { path };
    (host.to_string(), path.to_string())
}

/// JSON 值转 SQLite 参数
pub fn sv(v: Option<&Value>) -> Sql {
    match v {
        None | Some(Value::Null) => Sql::Null,
        Some(Value::Bool(b)) => Sql::Integer(*b as i64),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(Sql::Integer)
            .unwrap_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0))),
        Some(Value::String(s)) => Sql::Text(s.clone()),
        Some(other) => Sql::Text(other.to_string()),
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python 的 str(id)：字符串原样，数字不带引号
fn id_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// 设置 / 关注 / 规则
// ---------------------------------------------------------------------------

pub fn setting(db: &Connection, k: &str, default: &str) -> String {
    db.query_row("SELECT v FROM settings WHERE k=?1", [k], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .unwrap_or_else(|| default.to_string())
}

/// 自动任务的一次结果（带 at）里记下「从什么时候起一直失败」：上次也失败就沿用那次的起点
pub fn keep_since(prev: &Value, last: &mut Value) {
    if failed(last) {
        last["since"] = if failed(prev) && prev["since"].is_i64() { prev["since"].clone() } else { last["at"].clone() };
    }
}

fn failed(v: &Value) -> bool {
    v["error"].is_string() || v["err"].is_string() || v["ok"] == false
}

/// 一直失败满 6 小时才算停了（短时断网会自己好）：{k, since, err}
pub fn stuck(k: &str, last: &Value) -> Option<Value> {
    let since = last["since"].as_i64().filter(|t| failed(last) && now() - t > 6 * 3600)?;
    Some(serde_json::json!({ "k": k, "since": since, "err": last["error"].as_str().or(last["err"].as_str()).unwrap_or("") }))
}

pub fn set_setting(db: &Connection, k: &str, v: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO settings VALUES(?1,?2) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
        [k, v],
    )?;
    Ok(())
}

pub fn platform_list(db: &Connection) -> rusqlite::Result<Vec<Obj>> {
    rows(db, "SELECT host, label, enabled, created FROM platforms ORDER BY created DESC", [])
}

/// 关掉的接口，拼成 host+path 下发，插件与 split_url 同一切法比对
pub fn muted_keys(db: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut st = db.prepare("SELECT host || path FROM muted")?;
    let keys = st.query_map([], |r| r.get(0))?.collect();
    keys
}

/// 下发给插件的域名列表：只有开着的
pub fn enabled_hosts(db: &Connection) -> rusqlite::Result<Vec<String>> {
    Ok(platform_list(db)?
        .iter()
        .filter(|p| p.get("enabled").and_then(Value::as_i64).unwrap_or(0) != 0)
        .filter_map(|p| p.get("host").and_then(Value::as_str).map(str::to_string))
        .collect())
}

/// 用户可能粘整条网址进来，只留域名；校验成 Chrome match pattern 能接受的形状
pub fn normalize_host(input: &str) -> Option<String> {
    let s = input.trim().to_lowercase();
    let host = if s.contains("://") { split_url(&s).0 } else { s.split(['/', '?', '#']).next().unwrap_or("").to_string() };
    let host = host.split(':').next().unwrap_or("").to_string();
    let bare = host.strip_prefix("*.").unwrap_or(&host);
    let ok = !bare.is_empty()
        && bare.contains('.')
        && !bare.contains('*')
        && bare.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !bare.starts_with('.')
        && !bare.ends_with('.');
    ok.then_some(host)
}

pub fn mapping_list(db: &Connection) -> rusqlite::Result<Vec<Obj>> {
    rows(
        db,
        "SELECT pattern, item_path, fields, note, created, COALESCE(kind,'product') AS kind, \
         version, origin, entity, COALESCE(host,'') AS host, status, hits, produced, last_hit \
         FROM mappings ORDER BY created DESC",
        [],
    )
}

pub fn known_patterns(db: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut out: Vec<String> = BUILTIN.iter().map(|s| s.to_string()).collect();
    let mut st = db.prepare_cached("SELECT pattern FROM mappings WHERE pattern IS NOT NULL ORDER BY created DESC")?;
    for p in st.query_map([], |r| r.get(0))? {
        out.push(p?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 字段提取
// ---------------------------------------------------------------------------

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// 点号路径取值：`spu.price.sellingPrice`。末尾可加 `/N` 做除法（分转元、佣金率还原）；
/// `/` 后面写另一个路径就是两个字段相除（`view_count/followers`），除数取不到或是 0 时为空。
pub fn dig(obj: &Value, path: &str) -> Value {
    let (mut path, mut div) = (path, None);
    if let Some((p, d)) = path.rsplit_once('/') {
        if let Ok(x) = d.parse::<f64>() {
            path = p;
            div = Some(x);
        } else if !p.is_empty() && !d.is_empty() {
            return match (dig(obj, p).as_f64(), dig(obj, d).as_f64()) {
                (Some(a), Some(b)) if b != 0.0 => json!(round2(a / b)),
                _ => Value::Null,
            };
        }
    }
    let mut cur = obj;
    for k in path.split('.').filter(|s| !s.is_empty()) {
        cur = match cur {
            Value::Object(m) => m.get(k).unwrap_or(&Value::Null),
            Value::Array(a) => k.parse::<usize>().ok().and_then(|i| a.get(i)).unwrap_or(&Value::Null),
            _ => &Value::Null,
        };
        if cur.is_null() {
            return Value::Null;
        }
    }
    match (div, cur.as_f64()) {
        (Some(d), Some(n)) => json!(round2(n / d)),
        _ => cur.clone(),
    }
}

/// 条目路径：在 dig 之上多认一个 `*` 段——取对象的全部值（数组的全部元素），后面的路径对每个值分别取，结果摊平。
/// 用于以 id 为键的结构，如小红书 `__INITIAL_STATE__` 的 `note.noteDetailMap.*.note`（SPEC 同步）
pub fn items_at(data: &Value, path: &str) -> Value {
    let segs: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    let Some(i) = segs.iter().position(|s| *s == "*") else { return dig(data, path) };
    let (head, tail) = (segs[..i].join("."), segs[i + 1..].join("."));
    let base = if head.is_empty() { data.clone() } else { dig(data, &head) };
    let vals: Vec<Value> = match base {
        Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
        Value::Array(a) => a,
        _ => vec![],
    };
    let mut out = vec![];
    for v in vals {
        match if tail.is_empty() { v } else { items_at(&v, &tail) } {
            Value::Array(a) => out.extend(a),
            Value::Null => {}
            x => out.push(x),
        }
    }
    Value::Array(out)
}

/// 按数据库里的配置提取，不需要写代码
#[cfg(test)]
pub fn config_extract(cfg: &Obj, data: &Value) -> Vec<Obj> {
    config_extract_ctx(cfg, data, &Obj::new())
}

/// ctx 是响应之外的上下文（host / path）：源路径写 `$path` / `$host` 就能把请求路径带进实体，
/// 比如 Amazon 变体要知道自己来自哪个商品页。这是 DSL v1 唯一的扩展。
pub fn config_extract_ctx(cfg: &Obj, data: &Value, ctx: &Obj) -> Vec<Obj> {
    let item_path = cfg.get("item_path").and_then(Value::as_str).unwrap_or("");
    let items = if item_path.is_empty() { data.clone() } else { items_at(data, item_path) };
    // 条目路径指向单个对象时当作一条（例如视频号一次只上报一个视频）
    let items = if items.is_object() { Value::Array(vec![items]) } else { items };
    let Some(items) = items.as_array() else { return vec![] };
    let fields: Obj = cfg
        .get("fields")
        .and_then(Value::as_str)
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let mut out = vec![];
    for it in items {
        let (mut rec, mut extra) = (Obj::new(), Obj::new());
        // 条目自己的字段（直接取值，不含拼出来的模板和请求上下文）有没有取到东西
        let (mut own_fields, mut own_hit) = (false, false);
        for (target, src) in &fields {
            let src = src.as_str().unwrap_or("");
            let val = if let Some(tpl) = src.strip_prefix('=') {
                fill(tpl, it, ctx)
            } else {
                match src.strip_prefix('$') {
                    Some(var) => ctx.get(var).cloned().unwrap_or(Value::Null),
                    None => dig(it, src),
                }
            };
            if target != "id" && !src.starts_with('=') && !src.starts_with('$') {
                own_fields = true;
                own_hit |= !val.is_null();
            }
            match target.strip_prefix("extra.") {
                Some(k) => extra.insert(k.to_string(), val),
                None => rec.insert(target.clone(), val),
            };
        }
        let id = rec.get("id").cloned().unwrap_or(Value::Null);
        if id.is_null() || id == "" {
            continue;
        }
        // 直接取值的字段（id、模板、上下文以外）全空的条目不带自己的信息，不入库：列表里夹着的别种条目
        // （如小红书搜索结果里的「大家都在搜」）也有 id、甚至能拼出链接，靠这条挡掉，不用给 DSL 加筛选语法
        if own_fields && !own_hit {
            continue;
        }
        rec.insert("id".into(), json!(id_str(&id)));
        rec.insert("extra".into(), Value::Object(extra));
        out.push(rec);
    }
    out
}

/// 模板源：`=https://x.com/{handle}/status/{id}`，花括号里是点号路径或 `$host` / `$path` / `$q.<查询参数>`。
/// 主要用来拼原文链接。任何一处取不到值就整条返回 null，不产出坏链接。
fn fill(tpl: &str, it: &Value, ctx: &Obj) -> Value {
    let mut out = String::new();
    let mut rest = tpl;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else { break };
        let expr = &rest[i + 1..i + j];
        let v = match expr.strip_prefix('$') {
            Some(var) => dig(&Value::Object(ctx.clone()), var),
            None => dig(it, expr),
        };
        let s = match &v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        if s.is_empty() {
            return Value::Null;
        }
        out.push_str(&rest[..i]);
        out.push_str(&s);
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    json!(out)
}

/// 接口里的金额单位是分
fn yuan(v: &Value) -> Value {
    v.as_f64().map(|c| json!(round2(c / 100.0))).unwrap_or(Value::Null)
}

/// 店铺评分 457 -> 4.57；0 表示暂无评分，别当成 0 分参与排序
fn score(v: &Value) -> Value {
    match v.as_f64() {
        Some(n) if n > 0.0 => json!(round2(n / 100.0)),
        _ => Value::Null,
    }
}

fn names(v: &Value, key: &str) -> Value {
    json!(v.as_array().map(|a| a.iter().map(|x| x[key].clone()).collect::<Vec<_>>()).unwrap_or_default())
}

/// 选品广场列表 ecListSelectionSpuItems。价格口径按页面 UI 对齐：
/// sellingPrice 2980 -> ¥29.80，commission 1162 -> ¥11.62，commissionRate 390000 -> 39%
fn selection_spu_items(data: &Value) -> Vec<Obj> {
    if data["code"].as_i64() != Some(0) {
        return vec![];
    }
    let mut out = vec![];
    for it in data["spuItems"].as_array().into_iter().flatten() {
        let spu = &it["spu"];
        if !truthy(&spu["id"]) {
            continue;
        }
        let (price, sales, comm, shop) =
            (&spu["price"], &spu["sales"], &it["promote"]["commission"], &it["shop"]);
        let ratings = &shop["detailedSellerRating"];
        let rate = comm["commissionRate"].as_f64().filter(|r| *r != 0.0).map(|r| json!(r / 10000.0));
        let sub: Obj = [("detailedSpuRating", "spu"), ("detailedDeliverRating", "deliver"), ("detailedServiceRating", "service")]
            .iter()
            .map(|(k, short)| (short.to_string(), score(&ratings[*k]["score"])))
            .collect();
        let mut rec = Obj::new();
        rec.insert("id".into(), json!(id_str(&spu["id"])));
        rec.insert("title".into(), spu["name"].clone());
        rec.insert("short_title".into(), if truthy(&spu["shortName"]) { spu["shortName"].clone() } else { Value::Null });
        rec.insert("shop".into(), shop["name"].clone());
        rec.insert("price".into(), yuan(&price["sellingPrice"]));
        rec.insert("commission".into(), yuan(&comm["commission"]));
        rec.insert("commission_rate".into(), rate.unwrap_or(Value::Null));
        rec.insert("month_sales".into(), sales["monthlySales"].clone());
        rec.insert("cumulative_sales".into(), sales["cumulativeSales"].clone());
        rec.insert("stock".into(), spu["stock"]["totalStock"].clone());
        rec.insert("shop_rating".into(), score(&ratings["detailedRating"]["score"]));
        rec.insert("cover".into(), spu["headImage"].clone());
        rec.insert("extra".into(), json!({
            "commission_desc": comm["commissionRateDesc"],
            "commission_type": comm["commissionType"],
            "final_price": yuan(&price["finalPrice"]),
            "final_commission": yuan(&comm["finalCommission"]),
            "guarantees": names(&spu["guaranteeShows"], "desc"),
            "benefits": names(&spu["benefits"], "name"),
            "brand_flags": names(&it["brand"]["flags"], "name"),
            "spu_link": it["spuLink"]["link"],
            "shop_app_id": shop["appId"],
            "shop_sub_ratings": sub,
        }));
        out.push(rec);
    }
    out
}

/// 一次提取的结果：记录 + 它们该归到哪个平台 / 实体类型 / 卡
pub struct Hit {
    pub items: Vec<Obj>,
    /// 规则名（映射 pattern 或内置提取器名），兼容按来源查
    pub source: String,
    /// product 进商品表，其余进实体表
    pub kind: String,
    pub platform: String,
    pub entity: String,
    pub card: String,
    pub version: String,
    /// 命中的是 mappings 表里的规则（要记账），而不是内置提取器
    pub mapped: bool,
    /// 列表还在、只是一条也没有（没人评论的视频）：卡没坏，不算空转
    pub blank: bool,
}

impl Hit {
    fn none() -> Self {
        Hit { items: vec![], source: String::new(), kind: String::new(), platform: String::new(), entity: String::new(), card: String::new(), version: String::new(), mapped: false, blank: false }
    }
}

/// 条目路径指的列表还在、只是空的；路径带 `*` 的看 `*` 前面那一段
fn blank_list(cfg: &Obj, data: &Value) -> bool {
    let path = cfg.get("item_path").and_then(Value::as_str).unwrap_or("");
    match dig(data, path.split('*').next().unwrap_or("")) {
        Value::Array(a) => a.is_empty(),
        Value::Object(m) => path.contains('*') && m.is_empty(),
        _ => false,
    }
}

/// 从映射行推出 (平台, 实体, 卡 id, 版本)：origin 形如 market:<平台>/<卡>@<版本>，或 local:<平台>，没有就是 local。
/// 用户改过的市场卡 origin 带 forked: 前缀，解析时去掉，归属不变。
pub fn mapping_meta(cfg: &Obj) -> (String, String, String, String) {
    let s = |k: &str| cfg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let origin = s("origin");
    let origin = origin.strip_prefix("forked:").unwrap_or(&origin).to_string();
    let (platform, card) = if let Some(rest) = origin.strip_prefix("market:") {
        let id = rest.split('@').next().unwrap_or("");
        (id.split('/').next().unwrap_or("local").to_string(), id.to_string())
    } else if let Some(p) = origin.strip_prefix("local:") {
        (p.to_string(), String::new())
    } else {
        ("local".into(), String::new())
    };
    (platform, s("entity"), card, s("version"))
}

#[cfg(test)]
pub fn extract(db: &Connection, host: &str, path: &str, data: &Value) -> Hit {
    extract_q(db, host, path, "", data)
}

/// 请求网址的查询参数原样（不解码）放进映射上下文 `$q.<名字>`，
/// 例如小红书评论接口带着笔记的 xsec_token，原文链接要靠它才能打开
pub fn query_obj(query: &str) -> Value {
    let q: Obj = query
        .split('#').next().unwrap_or("")
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect();
    Value::Object(q)
}

pub fn extract_q(db: &Connection, host: &str, path: &str, query: &str, data: &Value) -> Hit {
    extract_with(&mapping_list(db).unwrap_or_default(), host, path, query, data)
}

/// 同 extract_q，映射表由调用方读好（重跑历史时几十万条共用一份）
fn extract_with(maps: &[Obj], host: &str, path: &str, query: &str, data: &Value) -> Hit {
    for key in BUILTIN {
        if path.contains(key) {
            return Hit {
                items: selection_spu_items(data),
                source: key.to_string(),
                kind: "product".into(),
                platform: "weixin".into(),
                entity: "product".into(),
                card: String::new(),
                version: String::new(),
                mapped: false,
                blank: false,
            };
        }
    }
    // 一个接口可能合得上两张卡（B 站的 /wbi/view 和 /view/detail）：先到的取不出来就让下一张试，都取不出来记在先到的那张上
    let mut first = None;
    for cfg in maps {
        let pattern = cfg.get("pattern").and_then(Value::as_str).unwrap_or("");
        // 映射卡可以限定域名，避免 feed 这种短片段误伤别的平台
        let want_host = cfg.get("host").and_then(Value::as_str).unwrap_or("");
        if !pattern.is_empty() && path_has(path, pattern) && (want_host.is_empty() || host.contains(want_host)) {
            let kind = cfg.get("kind").and_then(Value::as_str).unwrap_or("product").to_string();
            let (platform, entity, card, version) = mapping_meta(cfg);
            let mut ctx = Obj::new();
            ctx.insert("host".into(), json!(host));
            ctx.insert("path".into(), json!(path));
            ctx.insert("q".into(), query_obj(query));
            let items = config_extract_ctx(cfg, data, &ctx);
            let blank = items.is_empty() && blank_list(cfg, data);
            let hit = Hit { items, source: pattern.to_string(), kind, platform, entity, card, version, mapped: true, blank };
            if !hit.items.is_empty() {
                return hit;
            }
            first.get_or_insert(hit);
        }
    }
    first.unwrap_or_else(Hit::none)
}

/// 单测用：按「现在」入库（正式入库走 ingest_rows，同步进来的带原采集时间）
#[cfg(test)]
pub fn store(db: &Connection, hit: &Hit) -> rusqlite::Result<()> {
    store_at(db, hit, None)
}

/// 飞书文档的分段：和库里同一篇合并、按页面顺序还原全文，再按映射卡 feishu/doc 入成一条。入库与 reparse 都走这里。
/// 打开一次文档会连着到好几段，全文每段都变：两分钟内到的算同一次（沿用上次的时间——不另存旧版本、采到次数不加）
fn feishu_doc(db: &Connection, host: &str, path: &str, data: &Value, seen: Option<i64>) -> rusqlite::Result<usize> {
    if path != crate::feishu_docs::CHUNKS {
        return Ok(0);
    }
    let mut n = 0;
    for doc in crate::feishu_docs::assemble(db, data) {
        let last: Option<i64> = db
            .query_row("SELECT last_seen FROM entities WHERE platform='feishu' AND kind='doc' AND id=?1", [doc["id"].as_str().unwrap_or("")], |r| r.get(0))
            .optional()?;
        let at = seen.unwrap_or_else(now);
        let seen = match last {
            Some(l) if (at - l).abs() < 120 => Some(l),
            _ => seen,
        };
        let hit = extract_q(db, host, crate::feishu_docs::DOCS, "", &json!({ "docs": [doc] }));
        store_at(db, &hit, seen)?;
        n += hit.items.len();
    }
    Ok(n)
}

/// `seen` = 这批数据当初被采到的时间（重跑历史原始记录时传原始记录的 ts）。
/// 重跑时：实体时间用原始记录的时间而不是「现在」；不记卡的命中统计——
/// 以前每重跑一次就把所有实体刷成「刚看到」、命中数翻倍，旧的空响应还会把正常的卡误标成失效
pub(crate) fn store_at(db: &Connection, hit: &Hit, seen: Option<i64>) -> rusqlite::Result<()> {
    if hit.kind == "record" {
        upsert_entities(db, hit, seen)?;
    } else {
        upsert_products(db, &hit.items, &hit.source, seen)?;
    }
    if hit.mapped && seen.is_none() {
        // 记账：命中了但连续 3 次一条都提不出来，多半是网站改版了，标 stale 让控制台和 list_mappings 看得见
        let (n, ok) = (hit.items.len() as i64, hit.blank || !hit.items.is_empty());
        db.execute(
            "UPDATE mappings SET hits = hits + 1, produced = produced + ?1, last_hit = ?2, \
             zero_streak = CASE WHEN ?4 THEN 0 ELSE zero_streak + 1 END, \
             status = CASE WHEN NOT ?4 AND zero_streak + 1 >= 3 THEN 'stale' ELSE 'ok' END \
             WHERE pattern = ?3",
            params![n, now(), hit.source, ok],
        )?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 发布样本用的脱敏：数字 / 布尔 / id 类字段保留（校验靠它们），账号类字段换成同值同占位的假值，
// 其余字符串截到 20 字。样本从用户自己的库里截，里面有自己的账号信息和别人的用户 ID。
// ---------------------------------------------------------------------------

const KEEP_KEYS: &[&str] = &["id", "note_id", "cursor", "status", "type", "model_type"];
const PLACEHOLDER_KEYS: &[(&str, &str)] =
    &[("user_id", "user"), ("nickname", "nick"), ("xsec_token", "token"), ("image", "img"), ("avatar", "img"), ("trace_id", "trace")];

#[derive(Default)]
pub struct Redactor {
    seen: std::collections::HashMap<(String, String), String>,
    counts: std::collections::HashMap<String, usize>,
}

impl Redactor {
    pub fn placeholders(&self) -> usize {
        self.seen.len()
    }

    fn placeholder(&mut self, prefix: &str, v: &str) -> String {
        if let Some(p) = self.seen.get(&(prefix.to_string(), v.to_string())) {
            return p.clone();
        }
        let n = self.counts.entry(prefix.to_string()).or_insert(0);
        *n += 1;
        let p = format!("{prefix}_{n}");
        self.seen.insert((prefix.to_string(), v.to_string()), p.clone());
        p
    }

    pub fn redact(&mut self, v: &Value, key: Option<&str>) -> Value {
        match v {
            Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), self.redact(x, Some(k)))).collect()),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.redact(x, key)).collect()),
            Value::String(s) => {
                let k = key.unwrap_or("");
                if KEEP_KEYS.contains(&k) {
                    return v.clone();
                }
                if let Some((_, prefix)) = PLACEHOLDER_KEYS.iter().find(|(pk, _)| *pk == k) {
                    return json!(self.placeholder(prefix, s));
                }
                if s.chars().count() <= 20 {
                    v.clone()
                } else {
                    json!(format!("{}…", s.chars().take(20).collect::<String>()))
                }
            }
            other => other.clone(),
        }
    }
}

/// 每条内容最多留几个旧版本
const VERSIONS_KEEP: i64 = 20;

/// 文字指纹：只看顶层的字符串字段（标题、正文、作者…）。数字不算，小红书把点赞数写成字符串，按字段名排除；
/// 网址也不算：封面、头像的签名每次采到都变，真正改过文字的版本会被这种「改动」挤出上限
fn text_sig(o: &Obj) -> Vec<(&String, &str)> {
    let mut v: Vec<(&String, &str)> = o.iter().filter(|(k, _)| !k.ends_with("_count")).filter_map(|(k, v)| v.as_str().map(|s| (k, s)))
        .filter(|(_, s)| !s.starts_with("http://") && !s.starts_with("https://")).collect();
    v.sort();
    v
}

/// 注意力信号：采到次数、是否在不同的日子又采到、旧版本个数
pub fn attention(db: &Connection, platform: &str, kind: &str, id: &str) -> Value {
    let r = db.query_row(
        "SELECT seen_count, first_seen, last_seen, (SELECT COUNT(*) FROM entity_versions v WHERE v.platform=e.platform AND v.kind=e.kind AND v.id=e.id) \
         FROM entities e WHERE platform=?1 AND kind=?2 AND id=?3",
        params![platform, kind, id],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, i64>(3)?)),
    );
    match r {
        Ok((n, f, l, v)) => json!({ "seen_count": n, "revisited": revisited(f, l), "versions": v }),
        Err(_) => Value::Null,
    }
}

fn revisited(first: Option<i64>, last: Option<i64>) -> bool {
    let day = |t: i64| chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local).date_naive());
    matches!((first, last), (Some(f), Some(l)) if day(f) != day(l))
}

/// 一条内容的当前版本与旧版本（新的在前）
pub fn versions(db: &Connection, platform: &str, kind: &str, id: &str) -> rusqlite::Result<Option<Value>> {
    let cur: Option<(String, i64)> = db
        .query_row("SELECT data, last_seen FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", params![platform, kind, id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((data, last)) = cur else { return Ok(None) };
    let mut st = db.prepare("SELECT data, seen_until, replaced_at FROM entity_versions WHERE platform=?1 AND kind=?2 AND id=?3 ORDER BY replaced_at DESC")?;
    let old: Vec<Value> = st
        .query_map(params![platform, kind, id], |r| {
            Ok(json!({ "data": serde_json::from_str::<Value>(&r.get::<_, String>(0)?).unwrap_or(Value::Null), "seen_until": r.get::<_, i64>(1)?, "replaced_at": r.get::<_, i64>(2)? }))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(json!({ "current": { "data": serde_json::from_str::<Value>(&data).unwrap_or(Value::Null), "last_seen": last }, "versions": old })))
}

/// 小红书、视频号把话题写成「#美甲[话题]#」，入库时收成「#美甲」。只在入库这一步去：
/// 映射卡取出来的要和公开映射库的样本一致，那是给所有版本用的约定
const TOPIC_MARK: &str = "[话题]#";

/// 实体表：字段不固定，整条存 JSON。
/// 同键再次出现时按字段合并：新数据里有值的覆盖，没有或为 null 的保留旧值
/// （公众号的阅读数和文章页分两路进来，各补各的字段）。
/// ponytail: 字段真的变成空了也不会清掉；需要时再给卡加「整条覆盖」开关
fn upsert_entities(db: &Connection, hit: &Hit, seen: Option<i64>) -> rusqlite::Result<()> {
    let now = seen.unwrap_or_else(now);
    let kind = if hit.entity.is_empty() { hit.source.as_str() } else { hit.entity.as_str() };
    for it in &hit.items {
        let Some(rid) = it.get("id").filter(|v| !v.is_null() && **v != "") else { continue };
        let mut payload: Obj = it.iter().filter(|(k, _)| *k != "extra").map(|(k, v)| (k.clone(), v.clone())).collect();
        if let Some(extra) = it.get("extra").and_then(Value::as_object) {
            payload.extend(extra.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if matches!(hit.platform.as_str(), "xiaohongshu" | "weixin") {
            for v in payload.values_mut() {
                if let Value::String(s) = v {
                    if s.contains(TOPIC_MARK) {
                        *s = s.replace(TOPIC_MARK, "");
                    }
                }
            }
        }
        let old: Option<(String, i64)> = db
            .query_row("SELECT data, last_seen FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", params![hit.platform, kind, id_str(rid)], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let is_new = old.is_none();
        // 更晚的一次采到时，旧的完整版本留着比较
        let mut before: Option<(Obj, i64)> = None;
        if let Some((text, old_seen)) = old {
            if let Ok(Value::Object(o)) = serde_json::from_str::<Value>(&text) {
                // 这批数据比库里的旧（重跑历史记录时常见）：库里已有的值优先，只补空缺，免得旧点赞数之类盖掉新的
                let older = now < old_seen;
                if now > old_seen {
                    before = Some((o.clone(), old_seen));
                }
                for (k, v) in o {
                    if (older && !v.is_null()) || payload.get(&k).is_none_or(Value::is_null) {
                        payload.insert(k, v);
                    }
                }
            }
        }
        // 上一次的浏览数（X 帖子标记的「近 N/小时」= 两次之差 ÷ 间隔）：上次采到已过 5 分钟才换成上次那一笔，
        // 不满 5 分钟保留更早的那笔（上面合并时已带过来），免得间隔太短算不出。点赞等数字不进版本，只能这样留一笔
        if let Some((o, old_seen)) = &before {
            if let (Some(v), true) = (o.get("view_count").filter(|v| v.is_number()), now - old_seen >= 300) {
                payload.insert("prev_view_count".into(), v.clone());
                payload.insert("prev_seen".into(), json!(old_seen));
            }
        }
        let pid = id_str(rid);
        // 平台封面链接带签名、几天就过期（小红书尤甚）：实时采到就预取一份到本地（imgcache），同插件资源；重跑历史时链接多半已失效，不取
        if seen.is_none() {
            if let Some(c) = payload.get("cover").and_then(Value::as_str) {
                crate::imgcache::prefetch(c);
            }
        }
        // 原貌版本：文字类字段变了才留旧版本；点赞、阅读这类数字变化不算，否则每看一次都多一个版本
        if let Some((o, old_seen)) = &before {
            if text_sig(o) != text_sig(&payload) {
                db.execute(
                    "INSERT INTO entity_versions (platform, kind, id, data, seen_until, replaced_at) VALUES (?1,?2,?3,?4,?5,?6)",
                    params![hit.platform, kind, pid, Value::Object(o.clone()).to_string(), old_seen, now],
                )?;
                db.execute(
                    "DELETE FROM entity_versions WHERE platform=?1 AND kind=?2 AND id=?3 AND rowid NOT IN \
                     (SELECT rowid FROM entity_versions WHERE platform=?1 AND kind=?2 AND id=?3 ORDER BY replaced_at DESC LIMIT ?4)",
                    params![hit.platform, kind, pid, VERSIONS_KEEP],
                )?;
            }
        }
        db.execute(
            "INSERT INTO entities (platform,kind,id,source,data,card,card_version,first_seen,last_seen) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?8) \
             ON CONFLICT(platform,kind,id) DO UPDATE SET source=excluded.source, data=excluded.data, \
             card=excluded.card, card_version=excluded.card_version, first_seen=MIN(first_seen, excluded.first_seen), \
             seen_count=seen_count + (excluded.last_seen > last_seen), last_seen=MAX(last_seen, excluded.last_seen)",
            params![hit.platform, kind, pid, hit.source, Value::Object(payload).to_string(), hit.card, hit.version, now],
        )?;
        // 首日漏斗「采到第一条」：实时采到的新内容才算，重跑历史与演示数据不算
        if is_new && seen.is_none() && !crate::demo::on() {
            crate::usage::hit("f:capture");
        }
    }
    Ok(())
}

/// 查实体：按平台 / 类型 / 来源 / 关键词 / 标签过滤，order_by 是 data 里的字段名。
/// tag 传 "-" 表示没有任何标签。返回行里 data 已解析成 fields，并附 tags。
/// 实体查询的 WHERE 子句 —— `query_entities` 取页和 `count_entities` 数总数必须用同一套过滤，
/// 否则分页器算出来的页数和实际能翻到的页对不上。
/// 表头筛选的一条条件：field 是卡里的字段名；op = like（包含）/ eq（等于）/ gte / lte（数字、时间范围）
#[derive(Debug, Clone)]
pub struct Filt {
    pub field: String,
    pub op: String,
    pub value: Value,
}

/// 前端传来的 JSON 数组 → 条件；字段名只许字母数字下划线（要拼进 JSON 路径），其余丢掉
pub fn parse_filters(s: &str) -> Vec<Filt> {
    serde_json::from_str::<Vec<Value>>(s)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|f| {
            let field = f["field"].as_str()?.to_string();
            let op = f["op"].as_str()?.to_string();
            (field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !field.is_empty() && ["like", "eq", "gte", "lte", "day"].contains(&op.as_str()))
                .then(|| Filt { field, op, value: f["value"].clone() })
        })
        .collect()
}

/// 把一条条件拼成 SQL：expr 是取该字段的表达式（实体是 json_extract，资源是列或 json_extract）
pub fn push_filter(expr: &str, f: &Filt, sql: &mut String, args: &mut Vec<Sql>) {
    let text = f.value.as_str().map(str::to_string).unwrap_or_else(|| f.value.to_string());
    match f.op.as_str() {
        "like" => {
            *sql += &format!(" AND CAST({expr} AS TEXT) LIKE ? ESCAPE '\\'");
            args.push(Sql::Text(like(&text)));
        }
        "eq" => {
            *sql += &format!(" AND CAST({expr} AS TEXT) = ?");
            args.push(Sql::Text(text));
        }
        "day" => {
            let Some(d) = f.value.as_i64().or_else(|| text.parse().ok()) else { return };
            *sql += &format!(" AND {expr} >= ? AND {expr} < ?");
            args.push(Sql::Integer(d));
            args.push(Sql::Integer(d + 86400));
        }
        op => {
            let Some(n) = f.value.as_f64().or_else(|| text.parse().ok()) else { return };
            *sql += &format!(" AND CAST({expr} AS REAL) {} ?", if op == "gte" { ">=" } else { "<=" });
            args.push(Sql::Real(n));
        }
    }
}

/// 按来源筛的条件（一个 `?`）：一个规则名；或数据页合并后的来源——成员规则名的 JSON 数组。
/// 同一平台同一类内容可能来自好几个接口（小红书笔记来自搜索、首页推荐、详情……），对用户就是一个来源（见 api::product_sources）
pub fn source_cond(source: &str) -> &'static str {
    if source.starts_with('[') {
        "source IN (SELECT value FROM json_each(?))"
    } else {
        "source = ?"
    }
}

/// 用到 idx_ent_col 那三个字段的语句才写上它的条件（按来源取的，来源本来就不空），别的语句不走它
fn cols(sql: String) -> String {
    if sql.contains("(data->>'$.") { sql.replacen(" AND source ", " AND source<>'' AND source ", 1) } else { sql }
}

/// 一条里的某个字段。idx_ent_col 里有的三个写成 ->>，一个字都不能差，不然用不上索引；
/// json_extract 不行：它的返回值带类型标记，SQLite 不肯拿索引里存的代替，照样去读正文
fn field_expr(f: &str) -> String {
    if matches!(f, "create_time" | "title" | "author") { format!("(data->>'$.{f}')") } else { format!("json_extract(data, '$.{}')", f.replace('\'', "''")) }
}

fn entity_filter(platform: &str, kind: &str, source: &str, keyword: &str, tag: &str, filters: &[Filt]) -> (String, Vec<Sql>) {
    let mut sql = " WHERE 1=1".to_string();
    let mut args: Vec<Sql> = vec![];
    for (cond, v) in [("platform = ?", platform), ("kind = ?", kind), (source_cond(source), source)] {
        if !v.is_empty() {
            sql += &format!(" AND {cond}");
            args.push(Sql::Text(v.into()));
        }
    }
    if !keyword.is_empty() {
        let (has, a) = crate::find::like_any("+e.rowid", &[keyword.into()], args.len(), None, "");
        sql += &format!(" AND {has}");
        args.extend(a);
    }
    // 表头筛选：按卡里的字段；`_first_seen` 是进库时间列（数据页概览条点柱子筛那一天）
    for f in filters {
        // `_keys`：只要这几条（值是 ["平台/类型/编号", …]；数据页按项目筛，由服务端自己拼进来）
        if f.field == "_keys" {
            // 拆成三段按主键查：拼成一串再比对用不上索引，取 1 条也要把所有来源扫一遍（80~100 毫秒，列表和计数各一遍）
            if let Some(keys) = f.value.as_array() {
                sql += " AND (e.platform, e.kind, e.id) IN (SELECT json_extract(value, '$[0]'), json_extract(value, '$[1]'), json_extract(value, '$[2]') FROM json_each(?))";
                args.push(Sql::Text(json!(keys.iter().filter_map(Value::as_str).map(|k| k.splitn(3, '/').collect()).collect::<Vec<Vec<&str>>>()).to_string()));
            }
            continue;
        }
        let expr = if f.field == "_first_seen" { "first_seen".to_string() } else { field_expr(&f.field) };
        push_filter(&expr, f, &mut sql, &mut args);
    }
    if tag == "-" {
        sql += " AND NOT EXISTS (SELECT 1 FROM entity_tags t WHERE t.platform=e.platform AND t.kind=e.kind AND t.id=e.id)";
    } else if !tag.is_empty() {
        sql += " AND EXISTS (SELECT 1 FROM entity_tags t WHERE t.platform=e.platform AND t.kind=e.kind AND t.id=e.id AND t.tag=?)";
        args.push(Sql::Text(tag.into()));
    }
    (sql, args)
}

/// 过滤后的实体总数（可按作者）。分页器的 `total` 用它 —— 必须是过滤之后的数，不是全表条数。「数据」页用
/// 某个来源某一列的取值与条数（表头筛选的候选），应用除这一列之外的其他筛选，最多 50 个
/// `q` 非空时只要含它的值（筛选弹层边打字边找，前 50 个之外的也找得到）
pub fn entity_field_values(db: &Connection, source: &str, field: &str, filters: &[Filt], q: &str) -> rusqlite::Result<Vec<Obj>> {
    let others: Vec<Filt> = filters.iter().filter(|f| f.field != field).cloned().collect();
    let (where_sql, mut args) = entity_filter("", "", source, "", "", &others);
    let mut has = "value IS NOT NULL AND CAST(value AS TEXT) <> ''".to_string();
    if !q.is_empty() {
        has += " AND CAST(value AS TEXT) LIKE ? ESCAPE '\\'";
        args.push(Sql::Text(like(q)));
    }
    // 每条只取一次这个字段：原来一条里取 4 次，825 篇公众号文章（正文 40 KB 一篇）要 0.6 秒，现在 0.12 秒
    rows(
        db,
        &cols(format!("WITH v AS MATERIALIZED (SELECT {} AS value FROM entities e{where_sql}) SELECT value, COUNT(*) AS n FROM v WHERE {has} GROUP BY value ORDER BY n DESC LIMIT 50", field_expr(field))),
        rusqlite::params_from_iter(args),
    )
}

pub fn count_entities_by(db: &Connection, platform: &str, kind: &str, source: &str, keyword: &str, tag: &str, filters: &[Filt]) -> rusqlite::Result<i64> {
    let (where_sql, args) = entity_filter(platform, kind, source, keyword, tag, filters);
    db.query_row(
        &cols(format!("SELECT COUNT(*) FROM entities e{where_sql}")),
        rusqlite::params_from_iter(args),
        |r| r.get(0),
    )
}

pub fn query_entities(
    db: &Connection, platform: &str, kind: &str, source: &str, keyword: &str, tag: &str, order_by: &str, desc: bool, limit: i64, offset: i64,
) -> rusqlite::Result<Vec<Obj>> {
    query_entities_by(db, platform, kind, source, keyword, tag, &[], order_by, desc, limit, offset)
}

/// 同 query_entities，多一个按作者过滤（「数据」页用）
#[allow(clippy::too_many_arguments)]
pub fn query_entities_by(
    db: &Connection, platform: &str, kind: &str, source: &str, keyword: &str, tag: &str, filters: &[Filt], order_by: &str, desc: bool, limit: i64, offset: i64,
) -> rusqlite::Result<Vec<Obj>> {
    // 先只排编号，再取这一页：连正文一起排，847 篇公众号文章要 0.3 秒，只排编号 0.09 秒
    let (where_sql, mut args) = entity_filter(platform, kind, source, keyword, tag, filters);
    args.push(Sql::Integer(limit));
    args.push(Sql::Integer(offset));
    entity_at(db, &ids_of(db, &format!("{where_sql}{} LIMIT ? OFFSET ?", entity_order(order_by, desc)), args)?)
}

fn ids_of(db: &Connection, rest: &str, args: Vec<Sql>) -> rusqlite::Result<Vec<i64>> {
    db.prepare(&cols(format!("SELECT e.rowid FROM entities e{rest}")))?.query_map(rusqlite::params_from_iter(args), |r| r.get(0))?.collect()
}

fn entity_order(order_by: &str, desc: bool) -> String {
    if order_by.is_empty() {
        return " ORDER BY last_seen DESC".into();
    }
    format!(" ORDER BY {} {}", field_expr(order_by), if desc { "DESC" } else { "ASC" })
}

/// 数据页带词搜索：对上的全部行号，按页面的次序。总数和每一页要的是同一遍比对（0.3 秒），一次拿全，翻页用 entity_at 直接取
pub fn entity_ids(db: &Connection, source: &str, keyword: &str, tag: &str, filters: &[Filt], order_by: &str, desc: bool) -> rusqlite::Result<Vec<i64>> {
    let (where_sql, args) = entity_filter("", "", source, keyword, tag, filters);
    ids_of(db, &format!("{where_sql}{}", entity_order(order_by, desc)), args)
}

/// 按行号取，次序照给的；取的时候已经删了的跳过
pub fn entity_at(db: &Connection, ids: &[i64]) -> rusqlite::Result<Vec<Obj>> {
    let mut out = vec![];
    for id in ids {
        out.extend(rows(db, &format!("SELECT {ENTITY_COLS} FROM entities e WHERE rowid=?1"), [id])?);
    }
    entity_rows(db, out)
}

const ENTITY_COLS: &str = "platform, kind, id, source, card, card_version, first_seen, last_seen, seen_count, \
     (SELECT COUNT(*) FROM entity_versions v WHERE v.platform=e.platform AND v.kind=e.kind AND v.id=e.id) AS versions, data";

fn entity_rows(db: &Connection, mut out: Vec<Obj>) -> rusqlite::Result<Vec<Obj>> {
    for r in &mut out {
        let fields = r.remove("data").and_then(|d| d.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok())).unwrap_or(Value::Null);
        r.insert("fields".into(), fields);
        let key = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        r.insert("tags".into(), json!(entity_tags(db, &key("platform"), &key("kind"), &key("id"))?));
        let t = |k: &str| r.get(k).and_then(Value::as_i64);
        r.insert("revisited".into(), json!(revisited(t("first_seen"), t("last_seen"))));
    }
    Ok(out)
}

/// 增量读取（方案 v4 第〇·五节「增量游标」）：first_seen 晚于 since 的实体，按先后从旧到新；
/// 返回的最后一条的 first_seen 就是下次的 since。
/// ponytail: 游标只用秒，同一秒进来的条数超过 limit 时下一页会漏掉其余几条；真遇到再换 (first_seen, rowid) 复合游标
pub fn entities_since(db: &Connection, platform: &str, kind: &str, since: i64, limit: i64) -> rusqlite::Result<Vec<Obj>> {
    let sql = format!(
        "SELECT {ENTITY_COLS} FROM entities e WHERE first_seen > ?1 AND (?2 = '' OR platform = ?2) AND (?3 = '' OR kind = ?3) ORDER BY first_seen, rowid LIMIT ?4"
    );
    entity_rows(db, rows(db, &sql, params![since, platform, kind, limit])?)
}

// ---------------------------------------------------------------------------
// 标注原语：五样东西 —— 标签集、实体上的标签与备注、来源、按标签查、导出带标签。没有工作流。
// ---------------------------------------------------------------------------

pub fn entity_tags(db: &Connection, platform: &str, kind: &str, id: &str) -> rusqlite::Result<Vec<Obj>> {
    rows(
        db,
        "SELECT tag, note, by, ts FROM entity_tags WHERE platform=?1 AND kind=?2 AND id=?3 ORDER BY ts",
        params![platform, kind, id],
    )
}

/// 收藏一条实体。只有人在控制台点星标；标签只留收藏，Agent 不再打标签
pub fn tag_entity(db: &Connection, platform: &str, kind: &str, id: &str, tag: &str, note: &str) -> Result<(), String> {
    if tag.trim() != "收藏" {
        return Err(format!("只能收藏，没有「{}」这种标记", tag.trim()));
    }
    let exists: i64 = db
        .query_row("SELECT COUNT(*) FROM entities WHERE platform=?1 AND kind=?2 AND id=?3", params![platform, kind, id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if exists == 0 {
        return Err(format!("没有实体 {platform}/{kind}/{id}"));
    }
    db.execute(
        "INSERT INTO entity_tags (platform,kind,id,tag,note,by,ts) VALUES (?1,?2,?3,'收藏',?4,'human',?5) \
         ON CONFLICT(platform,kind,id,tag) DO UPDATE SET note=excluded.note, ts=excluded.ts",
        params![platform, kind, id, note, now()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 取消收藏
pub fn untag_entity(db: &Connection, platform: &str, kind: &str, id: &str, tag: &str) -> rusqlite::Result<usize> {
    db.execute("DELETE FROM entity_tags WHERE platform=?1 AND kind=?2 AND id=?3 AND tag=?4", params![platform, kind, id, tag])
}

fn upsert_products(db: &Connection, items: &[Obj], source: &str, seen: Option<i64>) -> rusqlite::Result<()> {
    let now = seen.unwrap_or_else(now);
    for it in items {
        let Some(id) = it.get("id").filter(|v| truthy(v)) else { continue };
        let src = it.get("source").filter(|v| truthy(v)).map(id_str).unwrap_or_else(|| source.to_string());
        let extra = it.get("extra").cloned().unwrap_or_else(|| json!({})).to_string();
        let g = |k: &str| sv(it.get(k));
        // 首日漏斗「采到第一条」：同 upsert_entities，实时采到的新商品才算
        if seen.is_none() && !crate::demo::on() && !db.query_row("SELECT EXISTS(SELECT 1 FROM products WHERE id=?1)", [id_str(id)], |r| r.get::<_, bool>(0))? {
            crate::usage::hit("f:capture");
        }
        db.execute(
            "INSERT INTO products (id,title,short_title,shop,price,commission,commission_rate,\
             month_sales,cumulative_sales,stock,shop_rating,cover,source,extra,first_seen,last_seen) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?15) \
             ON CONFLICT(id) DO UPDATE SET title=COALESCE(excluded.title,title), short_title=COALESCE(excluded.short_title,short_title), \
             shop=COALESCE(excluded.shop,shop), price=COALESCE(excluded.price,price), commission=COALESCE(excluded.commission,commission), \
             commission_rate=COALESCE(excluded.commission_rate,commission_rate), month_sales=COALESCE(excluded.month_sales,month_sales), \
             cumulative_sales=COALESCE(excluded.cumulative_sales,cumulative_sales), stock=COALESCE(excluded.stock,stock), \
             shop_rating=COALESCE(excluded.shop_rating,shop_rating), cover=COALESCE(excluded.cover,cover), source=excluded.source, \
             extra=excluded.extra, first_seen=MIN(first_seen, excluded.first_seen), last_seen=MAX(last_seen, excluded.last_seen)",
            params![
                id_str(id), g("title"), g("short_title"), g("shop"), g("price"), g("commission"),
                g("commission_rate"), g("month_sales"), g("cumulative_sales"), g("stock"),
                g("shop_rating"), g("cover"), src, extra, now
            ],
        )?;
    }
    Ok(())
}

/// 命中位置前后各取 radius 个字符。ASCII 不分大小写，和 SQLite LIKE 口径一致。
pub fn snippet(body: &str, q: &str, radius: usize) -> String {
    let (lb, lq) = (body.to_ascii_lowercase(), q.to_ascii_lowercase());
    let chars: Vec<char> = body.chars().collect();
    let Some(pos) = lb.find(&lq) else {
        return chars.iter().take(radius * 2).collect();
    };
    let at = lb[..pos].chars().count();
    let start = at.saturating_sub(radius);
    let end = (at + q.chars().count() + radius).min(chars.len());
    let mut s: String = chars[start..end].iter().collect();
    if start > 0 {
        s.insert(0, '…');
    }
    if end < chars.len() {
        s.push('…');
    }
    s
}

/// 一张表最小和最大的行号，空表都是 0。两头要分开取：写成一句 `MIN(id), MAX(id)`，SQLite 会把索引从头扫到尾
/// （原始记录 34 万条，热的时候 0.12 秒、没有缓存 1.1 秒，搜索每要一段都白扫一遍）
pub fn ends(db: &Connection, table: &str) -> rusqlite::Result<(i64, i64)> {
    db.query_row(
        &format!("SELECT COALESCE((SELECT MIN(rowid) FROM {table}), 0), COALESCE((SELECT MAX(rowid) FROM {table}), 0)"),
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

/// 一段一段地找，几条只读连接同时读：`f(连接, 第几段)`，段从 0 排起。`stop` 说够了就不再取下一段，已经取走的做完，
/// 所以交回的总是最前面连着的几段。硬盘同时读几处比一处接一处快得多。只有一段，或库在内存里（测试），就在原来的连接上做
pub fn sweep<T: Send>(
    db: &Connection,
    n: usize,
    stop: impl Fn() -> bool + Sync,
    f: impl Fn(&Connection, usize) -> rusqlite::Result<T> + Sync,
) -> rusqlite::Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    let work = |db: &Connection| -> rusqlite::Result<Vec<(usize, T)>> {
        let mut got = vec![];
        loop {
            let i = next.fetch_add(1, Relaxed);
            if i >= n {
                return Ok(got);
            }
            got.push((i, f(db, i)?));
            if stop() {
                return Ok(got);
            }
        }
    };
    let mut out = match db.path().filter(|p| n > 1 && !p.is_empty()) {
        None => work(db)?,
        Some(path) => std::thread::scope(|s| {
            let one = || {
                let db = open_reader(Path::new(path))?;
                // 整趟在一个读事务里：边找边有新内容进来，也不会漏掉或重复正在挪位置的那条
                db.execute_batch("PRAGMA cache_size=-4096; BEGIN")?;
                work(&db)
            };
            let ways: Vec<_> = (0..n.min(8)).map(|_| s.spawn(one)).collect();
            ways.into_iter().map(|w| w.join().expect("搜索线程不会中途退出")).collect::<rusqlite::Result<Vec<_>>>()
        })?
        .into_iter()
        .flatten()
        .collect(),
    };
    out.sort_unstable_by_key(|x| x.0);
    Ok(out.into_iter().map(|x| x.1).collect())
}

/// 在原始响应正文里搜子串，按接口聚合：命中次数 + 最新一条的命中片段。相当于 F12 网络面板的搜索。
/// 从最新的往回搜，搜满 `budget` 就先交这一段，第二个返回值是下一段的起点（None = 搜到头了）：
/// 正文有 2.8 GB，全搜完要好几秒，没有缓存时十几秒，等全搜完才出结果等于没有结果
pub fn search_raw(db: &Connection, kw: &str, before: Option<i64>, budget: std::time::Duration) -> rusqlite::Result<(Vec<Obj>, Option<i64>)> {
    const STEP: i64 = 1000;
    let (start, pat) = (std::time::Instant::now(), like(kw));
    let (first, last) = ends(db, "raw")?;
    let top = before.unwrap_or(last + 1).min(last + 1);
    let n = ((top - first).max(0) as usize).div_ceil(STEP as usize);
    let parts = sweep(db, n, || start.elapsed() >= budget, |db, i| {
        let to = top - i as i64 * STEP;
        rows(
            db,
            "SELECT host, path, COUNT(*) AS hits, MAX(ts) AS last_ts, MAX(id) AS last_id FROM raw NOT INDEXED
             WHERE id >= ?2 AND id < ?3 AND body LIKE ?1 ESCAPE '\\' GROUP BY host, path ORDER BY last_id DESC",
            params![pat, to - STEP, to],
        )
    })?;
    let to = top - parts.len() as i64 * STEP;
    let mut eps: Vec<Obj> = vec![];
    for e in parts.into_iter().flatten() {
        match eps.iter_mut().find(|x| x["host"] == e["host"] && x["path"] == e["path"]) {
            Some(x) => {
                let n = x["hits"].as_i64().unwrap_or(0) + e["hits"].as_i64().unwrap_or(0);
                x.insert("hits".into(), json!(n));
            }
            None => eps.push(e),
        }
    }
    for e in &mut eps {
        // 摘录取这个接口最新命中的那条，按主键取
        let id = e.remove("last_id").and_then(|v| v.as_i64()).unwrap_or(0);
        let body: Option<String> = db.query_row("SELECT body FROM raw WHERE id=?1", [id], |r| r.get(0)).optional()?;
        e.insert("snippet".into(), json!(snippet(body.as_deref().unwrap_or(""), kw, 60)));
    }
    Ok((eps, (to > first).then_some(to)))
}

// ---------------------------------------------------------------------------
// 通用媒体链接提取：不依赖 JSON 结构，把树里所有字符串值扫一遍
// ---------------------------------------------------------------------------

const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "svg", "avif", "heic"];
const VIDEO_EXT: &[&str] = &["mp4", "m3u8", "mov", "webm", "flv", "m4v", "avi", "mkv"];

/// 判断链接是图还是视频；认不出来就不算媒体
pub fn media_kind(url: &str) -> Option<&'static str> {
    let lower = url.to_lowercase();
    let (path, query) = lower.split_once('?').unwrap_or((&lower, ""));
    let path = path.split('#').next().unwrap_or(path);
    let ext = path.rsplit('/').next().and_then(|seg| seg.rsplit_once('.')).map(|(_, e)| e).unwrap_or("");
    if IMAGE_EXT.contains(&ext) {
        return Some("image");
    }
    if VIDEO_EXT.contains(&ext) {
        return Some("video");
    }
    // 微信图床没有后缀，靠 wx_fmt 参数或域名认
    if query.contains("wx_fmt=") || path.contains("qpic.cn/") {
        return Some("image");
    }
    None
}

/// 从一段文本里挖出所有 http(s) 链接，`//` 开头的补成 https
pub fn scan_urls(text: &str, out: &mut Vec<String>) {
    if !text.contains("//") {
        return;
    }
    let is_delim = |c: char| c.is_whitespace() || "\"'<>()[]{}`\\".contains(c);
    for tok in text.split(is_delim) {
        let tok = tok.trim_end_matches(|c| ",.;:!?".contains(c));
        let url = if tok.starts_with("http://") || tok.starts_with("https://") {
            tok.to_string()
        } else if tok.starts_with("//") && tok.chars().nth(2).is_some_and(|c| c.is_ascii_alphanumeric()) {
            format!("https:{tok}")
        } else {
            continue;
        };
        if url.len() > 12 {
            out.push(url);
        }
    }
}

pub fn find_urls(data: &Value, out: &mut Vec<String>) {
    match data {
        Value::String(s) => scan_urls(s, out),
        Value::Array(a) => a.iter().for_each(|v| find_urls(v, out)),
        Value::Object(o) => o.values().for_each(|v| find_urls(v, out)),
        _ => {}
    }
}

/// 某接口所有原始响应里的媒体链接，去重计数。referer 取该链接第一次出现的页面地址，防盗链图床要用。
/// 只看最近 3000 条响应，解析在锁外做：以前不限条数、整段持全局库锁，MCP 不传路径时把 48 万条
/// 响应体全读进内存逐条解析，实测 33 秒、整个应用卡住
pub fn media_for(app: &App, host: &str, path_pat: &str) -> rusqlite::Result<Vec<Obj>> {
    // 只读连接，不占全局库锁。带 host 就是界面接口列表里那一个接口：精确匹配走 (host, path, ts) 索引、取最近 800 条；
    // 不带 host（Agent 按路径片段）照旧最多 3000 条
    let db = app.reader()?;
    let recs: Vec<(String, String)> = if host.is_empty() {
        db.prepare("SELECT url, body FROM raw WHERE path LIKE ?1 ESCAPE '\\' ORDER BY ts DESC LIMIT 3000")?
            .query_map([like(path_pat)], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    } else {
        db.prepare("SELECT url, body FROM raw WHERE host=?1 AND path=?2 ORDER BY ts DESC LIMIT 800")?
            .query_map([host, path_pat], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut seen: std::collections::HashMap<String, (i64, &'static str, String)> = Default::default();
    let mut order = vec![];
    for (page, body) in &recs {
        let Ok(data) = serde_json::from_str::<Value>(body) else { continue };
        let mut urls = vec![];
        find_urls(&data, &mut urls);
        let referer = page
            .split_once("://")
            .map(|(s, r)| format!("{s}://{}/", r.split('/').next().unwrap_or("")))
            .unwrap_or_default();
        for u in urls {
            let Some(kind) = media_kind(&u) else { continue };
            match seen.get_mut(&u) {
                Some(e) => e.0 += 1,
                None => {
                    seen.insert(u.clone(), (1, kind, referer.clone()));
                    order.push(u);
                }
            }
        }
    }
    let mut out: Vec<Obj> = order
        .into_iter()
        .map(|u| {
            let (n, kind, referer) = &seen[&u];
            let mut o = Obj::new();
            o.insert("url".into(), json!(u));
            o.insert("kind".into(), json!(kind));
            o.insert("n".into(), json!(n));
            o.insert("referer".into(), json!(referer));
            o
        })
        .collect();
    out.sort_by_key(|o| -o["n"].as_i64().unwrap_or(0));
    out.truncate(2000);
    Ok(out)
}

/// 稳定的短哈希，用来给没有像样文件名的链接起名，重复下载能直接跳过
pub fn short_hash(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", (h >> 32) as u32 ^ h as u32)
}

/// 下载落盘用的文件名：`<hash8>-<原名>`，原名取不到或没后缀就按类型补
/// 商品封面落盘路径。id 来自抓到的响应，不可信：只留安全字符，杜绝 ..\ 写出目录
pub fn cover_file(dir: &std::path::Path, id: &str) -> std::path::PathBuf {
    let name: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || "_-".contains(*c)).take(80).collect();
    dir.join(format!("{}.jpg", if name.is_empty() { "_" } else { &name }))
}

pub fn media_filename(url: &str, kind: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let base: String = path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
        .take(60)
        .collect();
    let has_ext = base.rsplit_once('.').is_some_and(|(_, e)| !e.is_empty() && e.len() <= 5);
    let name = if base.is_empty() || base == "." { "media".to_string() } else { base };
    let ext = if has_ext { "" } else if kind == "video" { ".mp4" } else { ".jpg" };
    format!("{}-{name}{ext}", short_hash(url))
}

/// 卡的路径片段是否命中：默认「路径里含这段」；片段里的 `*` 匹配任意一段（B站 视频页
/// `/video/*/_dom/__INITIAL_STATE__`——小红书已用 `/_dom/__INITIAL_STATE__`，片段是映射表主键，同名装不进去）
pub fn path_has(path: &str, pattern: &str) -> bool {
    let mut rest = path;
    for (i, seg) in pattern.split('*').enumerate() {
        match rest.find(seg) {
            // 第一段之后的每段都要出现在前一段后面
            Some(at) if i == 0 || !seg.is_empty() => rest = &rest[at + seg.len()..],
            Some(_) => {}
            None => return false,
        }
    }
    true
}

/// 要重跑的原始记录编号，从旧到新；patterns 为 None 是全部。
/// 先在路径索引上跳着列出有哪些路径（几百个），命中的（与 extract_q 同一规则 path_has）再按路径取编号，全程不碰正文：
/// 原来拿片段逐行去比整张原始记录表，2.7 GB 的库光找就要二十多秒
fn raw_ids(db: &Connection, patterns: Option<&[String]>) -> rusqlite::Result<Vec<i64>> {
    let ids = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> rusqlite::Result<Vec<i64>> { db.prepare_cached(sql)?.query_map(p, |r| r.get(0))?.collect() };
    let Some(patterns) = patterns else { return ids("SELECT id FROM raw ORDER BY id", &[]) };
    let paths: Vec<String> = db
        .prepare(
            "WITH RECURSIVE s(p) AS (SELECT MIN(path) FROM raw UNION ALL SELECT (SELECT MIN(path) FROM raw WHERE path > s.p) FROM s WHERE s.p IS NOT NULL)
             SELECT p FROM s WHERE p IS NOT NULL",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = vec![];
    for path in paths.iter().filter(|x| patterns.iter().any(|p| path_has(x, p))) {
        out.extend(ids("SELECT id FROM raw WHERE path = ?1", &[path])?);
    }
    out.sort_unstable();
    Ok(out)
}

/// 只重跑路径命中这些片段的原始记录（装平台包、加映射之后）
pub fn reparse_paths_shared(app: &App, patterns: &[String]) -> rusqlite::Result<Value> {
    let ids = raw_ids(&*app.reader()?, Some(patterns))?;
    reparse(app, ids)
}

/// 补了解析规则后，用历史原始记录全量重跑一遍
pub fn reparse_shared(app: &App) -> rusqlite::Result<Value> {
    let ids = raw_ids(&*app.reader()?, None)?;
    reparse(app, ids)
}

/// 应用更新换了映射卡：窗口出来以后在后台把历史原始包按新卡重跑一遍。没跑完就退出的，下次启动从头再来
pub fn reparse_due(app: &App) {
    let due: Vec<String> = serde_json::from_str(&app.read(|db| setting(db, "reparse_due", "[]"))).unwrap_or_default();
    if due.is_empty() {
        return;
    }
    match reparse_paths_shared(app, &due).and_then(|r| set_setting(&app.db(), "reparse_due", "[]").map(|_| r)) {
        Ok(r) => crate::slog!("[nuttle] 新映射卡已重跑历史记录: {r}"),
        Err(e) => crate::elog!("[nuttle] 新映射卡重跑历史记录失败，下次启动再试：{e}"),
    }
}

/// 读正文和解析在锁外做（只读连接），写的时候才拿全局库锁；一批最多 500 条、正文合计 8 MB：
/// 原来一次把 500 条正文读进内存（有的接口一条 1 MB）、拿着锁解析完，期间采集写入与所有按钮都停住
fn reparse(app: &App, ids: Vec<i64>) -> rusqlite::Result<Value> {
    let read = app.reader()?;
    let maps = mapping_list(&read)?;
    let mut get = read.prepare("SELECT ts, host, path, url, body FROM raw WHERE id = ?1")?;
    let (mut ids, mut n) = (ids.into_iter().peekable(), 0);
    while ids.peek().is_some() {
        let (mut batch, mut size) = (vec![], 0);
        while batch.len() < 500 && size < 8 << 20 {
            let Some(id) = ids.next() else { break };
            let row: Option<(i64, String, String, String, String)> =
                get.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).optional()?;
            let Some((ts, host, path, url, body)) = row else { continue };
            size += body.len();
            let Ok(data) = serde_json::from_str::<Value>(&body) else { continue };
            let hit = extract_with(&maps, &host, &path, url.split_once('?').map_or("", |(_, q)| q), &data);
            // 飞书文档要拿原文把分段并起来，别的解析完就用不到原文了
            let doc = (path == crate::feishu_docs::CHUNKS).then_some(data);
            if doc.is_some() || !hit.items.is_empty() {
                batch.push((ts, host, path, doc, hit));
            }
        }
        if batch.is_empty() {
            continue;
        }
        let db = app.db();
        let tx = db.unchecked_transaction()?;
        for (ts, host, path, doc, hit) in &batch {
            store_at(&tx, hit, Some(*ts))?;
            n += hit.items.len();
            if let Some(d) = doc {
                n += feishu_doc(&tx, host, path, d, Some(*ts))?;
            }
        }
        tx.commit()?;
    }
    Ok(json!({
        "reparsed_items": n,
        "products": count(&read, "SELECT COUNT(*) FROM products", [])?,
        "entities": count(&read, "SELECT COUNT(*) FROM entities", [])?,
    }))
}

/// 清空之前把要删的那些行另存一份，只保留最近 10 份。只存这些行：整库复制的话，清一个接口的几条记录也要写几 GB、
/// 等几分钟。parts = 表、条件、条件的参数
pub fn backup_rows(app: &App, tag: &str, parts: &[(&str, &str, &[&dyn rusqlite::ToSql])]) -> Result<String, String> {
    std::fs::create_dir_all(&app.backups).map_err(|e| e.to_string())?;
    let dest = app.backups.join(format!("{}-{tag}.db", chrono::Local::now().format("%Y%m%d-%H%M%S%3f")));
    let copy = || -> rusqlite::Result<()> {
        // 另开一个连接来拷：WAL 模式下读不挡写，备份期间不占应用唯一连接的锁
        let db = Connection::open(&dest)?;
        db.execute("ATTACH ?1 AS src", [app.db_path.to_string_lossy()])?;
        for (table, cond, args) in parts {
            db.execute(&format!("CREATE TABLE {table} AS SELECT * FROM src.{table} WHERE {cond}"), *args)?;
        }
        Ok(())
    };
    if let Err(e) = copy() {
        let _ = std::fs::remove_file(&dest); // 写了一半的不留：磁盘满的时候就是它占着
        return Err(format!("备份未写入，未清空任何内容：{e}"));
    }
    let mut old: Vec<PathBuf> = std::fs::read_dir(&app.backups)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "db"))
        .collect();
    old.sort();
    for p in old.iter().rev().skip(10) {
        let _ = std::fs::remove_file(p);
    }
    Ok(dest.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    /// 清空前的备份只有要删的那些行；写不成就不留半截文件
    #[test]
    fn backup_holds_only_the_rows_to_be_cleared() {
        let dir = std::env::temp_dir().join(format!("nuttle-bak-{}", std::process::id()));
        let _rm = super::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = super::open(dir).unwrap();
        for (ts, path) in [(1, "/a"), (2, "/b"), (3, "/a")] {
            app.db().execute("INSERT INTO raw (ts, source, host, path, url, body) VALUES (?1, 't', 'h.test', ?2, '', '{}')", rusqlite::params![ts, path]).unwrap();
        }
        let file = super::backup_rows(&app, "t", &[("raw", "path=?1", &[&"/a"])]).unwrap();
        let bak = rusqlite::Connection::open(&file).unwrap();
        assert_eq!(bak.query_row("SELECT COUNT(*), MAX(ts), MIN(host) FROM raw", [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))).unwrap(), (2, 3, "h.test".into()));
        let files = || std::fs::read_dir(&app.backups).unwrap().count();
        let had = files();
        assert!(super::backup_rows(&app, "t", &[("raw", "没有这一列=1", &[])]).unwrap_err().starts_with("备份未写入，未清空任何内容："));
        assert_eq!(files(), had);
    }

    /// 重开时的订正：连着登记两次的只留先登记的；会话标题按第一句话补全，自己改过的名字不动
    #[test]
    fn reopening_fixes_double_items_and_cut_titles() {
        let dir = std::env::temp_dir().join(format!("nuttle-fix-{}", std::process::id()));
        let _rm = super::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let long = "把会话列表里每一条的标题都写完整，不要只写到一半就省略，宽的地方明明放得下；\n第二行接着说，一直说到超过八十个字为止，后面这些就不用再写进标题里了，留着省略号就行，再多几个字凑够长度";
        {
            let app = super::open(dir.clone()).unwrap();
            let db = app.db();
            for (id, title, at) in [(1, "同一件", 100), (2, "同一件", 106), (3, "同一件", 5000), (4, "另一件", 101)] {
                db.execute("INSERT INTO work_items (id, project_id, platform, chat_id, kind, title, status, created, updated) VALUES (?1, 7, '', '', 'block', ?2, 'open', ?3, ?3)", rusqlite::params![id, title, at]).unwrap();
            }
            let cut: String = long.chars().take(30).collect::<String>() + "…";
            for (id, title) in [("a", cut.as_str()), ("b", "自己起的名字")] {
                db.execute("INSERT INTO agent_sessions (id, project, agent, title, st, created, updated) VALUES (?1, 'p', 'codex', ?2, 'idle', 0, 0)", [id, title]).unwrap();
                db.execute("INSERT INTO agent_events (session, id, kind, text, at) VALUES (?1, 1, 'me', ?2, 0), (?1, 2, 'me', '后来的一句', 0)", [id, long]).unwrap();
            }
        }
        let app = super::open(dir).unwrap();
        let db = app.db();
        let left: String = db.query_row("SELECT group_concat(id) FROM (SELECT id FROM work_items WHERE dismissed=0 ORDER BY id)", [], |r| r.get(0)).unwrap();
        assert_eq!(left, "1,3,4", "隔得久的同名是另一次，不动");
        let title = |id: &str| db.query_row("SELECT title FROM agent_sessions WHERE id=?1", [id], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!((title("a").chars().count(), title("a").contains('\n'), title("b")), (81, false, "自己起的名字".into()));
    }

    /// 同一线程拿着库锁又去拿（`if let … = f(&app.db())` 块里再 app.db()）：报错带位置，不再自己等自己卡死整个应用；之后库照常能用
    #[test]
    fn reentrant_db_panics_instead_of_deadlock() {
        let dir = std::env::temp_dir().join(format!("nuttle-reent-{}", std::process::id()));
        let _rm = super::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = super::open(dir).unwrap();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _a = app.db();
            let _b = app.db();
        }));
        assert!(r.is_err(), "重入要报错，不能卡住");
        assert!(app.db().query_row("SELECT 1", [], |r| r.get::<_, i64>(0)).is_ok(), "报错后库还能用");
    }

    /// 自动任务连着失败：起点不随每次重试往后挪，满 6 小时才算停了；成功一次就清掉
    #[test]
    fn failing_jobs_keep_their_first_failure() {
        use serde_json::json;
        let t = super::now();
        let mut a = json!({ "at": t - 7 * 3600, "error": "断网" });
        super::keep_since(&json!({ "at": 1, "messages": 3 }), &mut a);
        assert_eq!(a["since"], t - 7 * 3600);
        let mut b = json!({ "at": t, "ok": false, "err": "还是断网" });
        super::keep_since(&a, &mut b);
        assert_eq!(super::stuck("x", &b).unwrap(), json!({ "k": "x", "since": t - 7 * 3600, "err": "还是断网" }));
        let mut c = json!({ "at": t, "error": "刚失败" });
        super::keep_since(&json!({ "at": t - 9 * 3600, "ok": true }), &mut c);
        assert!(super::stuck("x", &c).is_none());
        assert!(super::stuck("x", &json!({ "at": t, "ok": true })).is_none());
    }

    /// 只读连接用完放回去接着用：读得到刚写进去的；写不进去；开着事务的不留
    #[test]
    fn readers_are_reused_and_see_latest() {
        let dir = std::env::temp_dir().join(format!("nuttle-reader-{}", std::process::id()));
        let _rm = super::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = super::open(dir).unwrap();
        for v in ["1", "2"] {
            super::set_setting(&app.db(), "reader_test", v).unwrap();
            assert_eq!(super::setting(&app.reader().unwrap(), "reader_test", ""), v);
            assert_eq!(app.readers.lock().unwrap().len(), 1, "用完放回去，下次不再新开");
        }
        assert!(super::set_setting(&app.reader().unwrap(), "reader_test", "3").is_err(), "只读连接写不进去");
        app.reader().unwrap().execute_batch("BEGIN; SELECT 1;").unwrap();
        assert_eq!(app.readers.lock().unwrap().len(), 0, "停在旧快照上的不留");
        assert_eq!(app.db().query_row("PRAGMA synchronous", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }

    /// 只有一条工作线程、库锁被别的线程占 300 毫秒时：异步任务里等锁不挡同一线程上的其它任务
    #[test]
    fn waiting_for_db_lock_does_not_stall_other_tasks() {
        use std::time::{Duration, Instant};
        let dir = std::env::temp_dir().join(format!("nuttle-dblock-{}", std::process::id()));
        let _rm = super::TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = std::sync::Arc::new(super::open(dir).unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let a = app.clone();
        let holder = std::thread::spawn(move || {
            let _g = a.db();
            tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        rx.recv().unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let took = rt.block_on(async {
            let a = app.clone();
            let waiter = tokio::spawn(async move { a.db().execute_batch("SELECT 1").unwrap() });
            tokio::task::yield_now().await;
            let t0 = Instant::now();
            tokio::spawn(async { for _ in 0..5 { tokio::time::sleep(Duration::from_millis(10)).await } }).await.unwrap();
            let took = t0.elapsed();
            waiter.await.unwrap();
            took
        });
        holder.join().unwrap();
        assert!(took < Duration::from_millis(200), "等锁的任务把唯一的工作线程卡住了：{took:?}");
    }

    /// 卡的路径片段带 * 通配——各段按顺序出现；不带 * 的照旧「含这段」
    #[test]
    fn card_pattern_wildcard() {
        let p = "/video/BV1GJ411x7h7/_dom/__INITIAL_STATE__";
        assert!(super::path_has(p, "/video/*/_dom/__INITIAL_STATE__"));
        assert!(super::path_has(p, "/_dom/__INITIAL_STATE__"));
        assert!(!super::path_has("/explore/abc/_dom/__INITIAL_STATE__", "/video/*/_dom/__INITIAL_STATE__"));
        assert!(!super::path_has("/_dom/__INITIAL_STATE__/video/x", "/video/*/_dom/__INITIAL_STATE__"), "顺序不对不算");
        assert!(super::path_has("/x/v2/reply/wbi/main", "/x/v2/reply"));
    }

    use super::*;

    /// 文字变了才留版本，数字变化不留，重跑历史不留、不加次数，上限 20
    #[test]
    fn entities_since_is_an_incremental_cursor() {
        let db = Connection::open_in_memory().unwrap();
        init_schema(&db).unwrap();
        for (id, kind, t) in [("a", "post", 100), ("b", "comment", 200), ("c", "post", 300)] {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('reddit',?1,?2,'t','{}',?3,?3)", params![kind, id, t]).unwrap();
        }
        let ids = |v: Vec<Obj>| v.iter().map(|r| r["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(ids(entities_since(&db, "", "", 0, 2).unwrap()), vec!["a", "b"], "从旧到新，受 limit 限制");
        assert_eq!(ids(entities_since(&db, "", "", 200, 10).unwrap()), vec!["c"], "游标之后的才给");
        assert_eq!(ids(entities_since(&db, "reddit", "post", 0, 10).unwrap()), vec!["a", "c"]);
    }

    #[test]
    fn prev_view_count_kept_for_recent_velocity() {
        let db = Connection::open_in_memory().unwrap();
        init_schema(&db).unwrap();
        let put = |views: i64, at: i64| {
            let mut h = Hit::none();
            (h.platform, h.entity, h.source) = ("x".into(), "post".into(), "t".into());
            h.items = vec![json!({ "id": "p1", "title": "t", "view_count": views }).as_object().unwrap().clone()];
            upsert_entities(&db, &h, Some(at)).unwrap();
        };
        let got = || {
            let d: Value = serde_json::from_str(&db.query_row("SELECT data FROM entities WHERE id='p1'", [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
            (d["prev_view_count"].as_i64(), d["prev_seen"].as_i64())
        };
        put(100, 1000);
        assert_eq!(got(), (None, None), "第一次采到没有上一笔");
        put(150, 1100);
        assert_eq!(got(), (None, None), "隔不到 5 分钟不记");
        put(900, 1400);
        assert_eq!(got(), (Some(150), Some(1100)), "隔满 5 分钟：上一次那笔");
        put(950, 1500);
        assert_eq!(got(), (Some(150), Some(1100)), "又隔不到 5 分钟：留着原来那笔");
        put(800, 900);
        assert_eq!(got(), (Some(150), Some(1100)), "重跑历史不动它");
    }

    /// 小红书、视频号的话题标记不入库；别处的原样留着（聊天里贴的是人家的原话）
    #[test]
    fn topic_marks_are_not_stored() {
        let db = Connection::open_in_memory().unwrap();
        init_schema(&db).unwrap();
        let raw = "笔记#美甲[话题]# #短甲[话题]#";
        for (p, want) in [("xiaohongshu", "笔记#美甲 #短甲"), ("wechat-local", raw)] {
            let mut h = Hit::none();
            (h.platform, h.entity, h.source) = (p.into(), "note".into(), "t".into());
            h.items = vec![json!({ "id": "n1", "title": raw }).as_object().unwrap().clone()];
            upsert_entities(&db, &h, Some(1)).unwrap();
            assert_eq!(versions(&db, p, "note", "n1").unwrap().unwrap()["current"]["data"]["title"], want);
        }
    }

    #[test]
    fn versions_and_seen_count() {
        let sig = |v: Value| text_sig(v.as_object().unwrap()).into_iter().map(|(k, s)| format!("{k}={s}")).collect::<Vec<_>>();
        assert_eq!(sig(json!({ "title": "a", "cover": "https://x/1?sign=1", "like_count": "12" })), sig(json!({ "title": "a", "cover": "https://x/1?sign=2", "like_count": "13" })), "签名和计数变了不算改动");
        let db = Connection::open_in_memory().unwrap();
        init_schema(&db).unwrap();
        let put = |title: &str, likes: i64, at: i64| {
            let mut h = Hit::none();
            (h.platform, h.entity, h.source) = ("reddit".into(), "post".into(), "t".into());
            h.items = vec![json!({ "id": "p1", "title": title, "likes": likes }).as_object().unwrap().clone()];
            upsert_entities(&db, &h, Some(at)).unwrap();
        };
        let att = || attention(&db, "reddit", "post", "p1");
        put("原标题", 1, 100);
        assert_eq!((att()["seen_count"].as_i64(), att()["versions"].as_i64()), (Some(1), Some(0)));
        put("原标题", 5, 200);
        assert_eq!((att()["seen_count"].as_i64(), att()["versions"].as_i64()), (Some(2), Some(0)), "只是数字变了：加次数，不留版本");
        put("改过的标题", 5, 300);
        let v = versions(&db, "reddit", "post", "p1").unwrap().unwrap();
        assert_eq!(v["versions"][0]["data"]["title"], "原标题", "旧版本留着");
        assert_eq!(v["versions"][0]["seen_until"], 200, "旧版本最后一次被看到是 200");
        assert_eq!(v["current"]["data"]["title"], "改过的标题");
        put("更早的标题", 1, 50);
        assert_eq!((att()["seen_count"].as_i64(), att()["versions"].as_i64()), (Some(3), Some(1)), "重跑历史：不加次数、不留版本");
        assert_eq!(versions(&db, "reddit", "post", "p1").unwrap().unwrap()["current"]["data"]["title"], "改过的标题", "历史数据不盖掉新的");
        for i in 0..25 {
            put(&format!("第{i}版"), 5, 400 + i);
        }
        assert_eq!(att()["versions"], VERSIONS_KEEP, "最多留 20 个");
        assert!(versions(&db, "reddit", "post", "nope").unwrap().is_none());
        assert!(!revisited(Some(1_792_400_000), Some(1_792_400_100)));
        assert!(revisited(Some(1_792_400_000), Some(1_792_400_000 + 3 * 86400)));
    }

    #[test]
    fn skips_items_with_nothing_but_an_id() {
        let mut cfg = Obj::new();
        cfg.insert("item_path".into(), json!("items"));
        cfg.insert("fields".into(), json!(r#"{"id":"id","title":"card.title","url":"=https://x/{id}?t={token}"}"#));
        let data = json!({ "items": [{ "id": "n1", "token": "t1", "card": { "title": "笔记" } }, { "id": "q1", "token": "t2", "model_type": "hot_query" }] });
        let out = config_extract(&cfg, &data);
        assert_eq!(out.len(), 1, "直接字段全空的条目不入库，哪怕能拼出链接");
        assert_eq!(out[0]["url"], "https://x/n1?t=t1");
        cfg.insert("fields".into(), json!(r#"{"id":"id"}"#));
        assert_eq!(config_extract(&cfg, &data).len(), 2, "卡本来就只取 id 时照常入库");
    }

    #[test]
    fn reparse_keeps_original_times_and_newer_values() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let hit = |likes: i64, title: Value| Hit {
            items: vec![[("id".to_string(), json!("n1")), ("likes".to_string(), json!(likes)), ("title".to_string(), title)].into_iter().collect()],
            kind: "record".into(),
            platform: "x".into(),
            entity: "note".into(),
            ..Hit::none()
        };
        store_at(&db, &hit(9, Value::Null), Some(200)).unwrap();
        // 重跑一条更早（ts=100）的记录：旧点赞数不盖掉新的，空缺照样补上，首次时间往前挪
        store_at(&db, &hit(3, json!("标题")), Some(100)).unwrap();
        let (data, first, last): (String, i64, i64) =
            db.query_row("SELECT data, first_seen, last_seen FROM entities WHERE id='n1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        let d: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(d["likes"], 9, "旧数据不覆盖新值");
        assert_eq!(d["title"], "标题", "旧数据仍补空缺");
        assert_eq!((first, last), (100, 200), "时间取原始记录的，不是重跑那一刻");
    }

    /// 换了卡：只重跑路径命中的原始记录（`*` 也算），跑完把待办清掉。正文搜索：一段一段往回搜，合起来一条不漏
    #[test]
    fn reparse_due_and_search_in_parts() {
        let dir = std::env::temp_dir().join(format!("nuttle-reparse-{}", std::process::id()));
        let _rm = TempDir(dir.clone());
        let app = open(dir).unwrap();
        for (id, path) in [(1, "/api/v1/list"), (2, "/api/v2/list"), (3, "/other"), (20_000, "/api/v1/list")] {
            let body = json!({ "items": [{ "id": id, "title": "标题" }] }).to_string();
            app.db().execute("INSERT INTO raw (id, ts, source, host, path, url, body) VALUES (?1,100,'t','h',?2,?2,?3)", params![id, path, body]).unwrap();
        }
        app.db().execute("INSERT INTO mappings (pattern, item_path, fields, created, kind) VALUES ('/api/*/list','items','{\"id\":\"id\",\"title\":\"title\"}',1,'record')", []).unwrap();
        set_setting(&app.db(), "reparse_due", r#"["/api/*/list"]"#).unwrap();
        reparse_due(&app);
        assert_eq!(count(&app.db(), "SELECT COUNT(*) FROM entities WHERE source='/api/*/list'", []).unwrap(), 3);
        assert_eq!(setting(&app.db(), "reparse_due", ""), "[]");
        assert_eq!(raw_ids(&app.db(), None).unwrap(), [1, 2, 3, 20_000]);

        let (mut hits, mut parts, mut next) = (0, 0, None);
        loop {
            let (found, n) = search_raw(&app.db(), "标题", next, std::time::Duration::ZERO).unwrap();
            hits += found.iter().map(|e| e["hits"].as_i64().unwrap()).sum::<i64>();
            (parts, next) = (parts + 1, n);
            if next.is_none() {
                break;
            }
        }
        assert_eq!((hits, parts), (4, 3), "20 段，一趟 8 条线程各搜一段");
        let (all, next) = search_raw(&app.db(), "标题", None, std::time::Duration::from_secs(9)).unwrap();
        assert_eq!((all.len(), all[0]["hits"].as_i64(), next), (3, Some(2), None), "同一接口合成一条，新的在前");
    }

    #[test]
    fn the_next_card_gets_its_turn_when_the_first_finds_nothing() {
        let card = |pattern: &str, path: &str| json!({"pattern": pattern, "item_path": path, "fields": "{\"id\":\"id\",\"title\":\"t\"}", "kind": "record"}).as_object().unwrap().clone();
        let maps = [card("/wbi/view", "data"), card("/view/detail", "data.View")];
        let run = |data: Value| {
            let hit = extract_with(&maps, "a.com", "/x/wbi/view/detail", "", &data);
            (hit.source, hit.items.len(), hit.blank)
        };
        assert_eq!(run(json!({"data": {"View": {"id": 7, "t": "标题"}}})), ("/view/detail".to_string(), 1, false));
        assert_eq!(run(json!({"data": {"other": 1}})), ("/wbi/view".to_string(), 0, false));
        assert_eq!(run(json!({"data": []})), ("/wbi/view".to_string(), 0, true), "列表还在、只是空的");
    }

    #[test]
    fn item_path_star_walks_object_values() {
        let d = json!({ "note": { "noteDetailMap": { "a1": { "note": { "noteId": "a1" } }, "b2": { "note": { "noteId": "b2" } }, "x": {} } } });
        let got = items_at(&d, "note.noteDetailMap.*.note");
        assert_eq!(got.as_array().map(|a| a.len()), Some(2), "没有 note 的值跳过");
        assert_eq!(items_at(&json!({ "l": [{ "c": [1, 2] }, { "c": [3] }] }), "l.*.c"), json!([1, 2, 3]), "数组也能 * 并摊平");
        assert_eq!(items_at(&d, "note.noteDetailMap.a1.note"), json!({ "noteId": "a1" }), "不带 * 与 dig 一致");
    }

    #[test]
    fn mcp_calls_count_items_and_keep_last() {
        assert_eq!(count_items("[1,2,3]"), Some(3));
        assert_eq!(count_items(r#"{"total":9,"items":[{},{}]}"#), Some(2));
        assert_eq!(count_items(r#"{"raw":5}"#), None);
        assert_eq!(count_items("不是 JSON"), None);
        assert_eq!(tool_error(r#"{"error":"没有配方 x"}"#).as_deref(), Some("没有配方 x"));
        assert_eq!(tool_error(r#"{"items":[]}"#), None);
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let c = McpCall { tool: "stats", args: "{}", n: None, bytes: 10, ms: 1, ok: true, err: "", caller: "" };
        for _ in 0..MCP_CALLS_KEEP + 3 {
            log_mcp_call(&db, &c).unwrap();
        }
        // 只留最近 MCP_CALLS_KEEP 条，删掉的是最早的
        assert_eq!(count(&db, "SELECT COUNT(*) FROM mcp_calls", []).unwrap(), MCP_CALLS_KEEP);
        assert_eq!(count(&db, "SELECT MIN(id) FROM mcp_calls", []).unwrap(), 4);
    }

    #[test]
    fn adopts_legacy_db_files() {
        let dir = std::env::temp_dir().join(format!("db_adopt_{}_{}", std::process::id(), now()));
        std::fs::create_dir_all(&dir).unwrap();
        // 最老的 localdata.db 直接迁到 nuttle.db，WAL / SHM 一起走
        for f in ["localdata.db", "localdata.db-wal", "localdata.db-shm"] {
            std::fs::write(dir.join(f), f).unwrap();
        }
        adopt_legacy_db(&dir);
        assert_eq!(std::fs::read_to_string(dir.join(DB_FILE)).unwrap(), "localdata.db");
        assert!(dir.join(format!("{DB_FILE}-wal")).exists() && dir.join(format!("{DB_FILE}-shm")).exists());
        assert!(!dir.join("localdata.db").exists());
        // 新库已经在了就不许覆盖，否则二次启动会把真数据冲掉
        std::fs::write(dir.join("localdata.db"), "stale").unwrap();
        adopt_legacy_db(&dir);
        assert_eq!(std::fs::read_to_string(dir.join(DB_FILE)).unwrap(), "localdata.db");
        std::fs::remove_dir_all(&dir).ok();

        // 两代旧库都在时取较新的 databridge.db
        let dir = std::env::temp_dir().join(format!("db_adopt2_{}_{}", std::process::id(), now()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("databridge.db"), "databridge").unwrap();
        std::fs::write(dir.join("localdata.db"), "localdata").unwrap();
        adopt_legacy_db(&dir);
        assert_eq!(std::fs::read_to_string(dir.join(DB_FILE)).unwrap(), "databridge");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn hosts() {
        assert_eq!(normalize_host(" https://Store.weixin.qq.com/talent/x?y=1 "), Some("store.weixin.qq.com".into()));
        assert_eq!(normalize_host("*.weixin.qq.com"), Some("*.weixin.qq.com".into()));
        assert_eq!(normalize_host("localhost:8787"), None);
        assert_eq!(normalize_host("a.*.com"), None);
        assert_eq!(normalize_host(""), None);
    }

    #[test]
    fn media_scan() {
        let v = json!({"a": "<img src=\"https://x.cn/p/1.JPG?x=1\"> and //cdn.io/v/a.mp4, https://mmbiz.qpic.cn/mmbiz_jpg/abc/0?wx_fmt=jpeg",
                       "b": ["http://x.cn/api/list", {"c": "https://x.cn/no.ext"}]});
        let mut urls = vec![];
        find_urls(&v, &mut urls);
        let media: Vec<(String, &str)> = urls.into_iter().filter_map(|u| media_kind(&u).map(|k| (u, k))).collect();
        assert_eq!(media, vec![
            ("https://x.cn/p/1.JPG?x=1".to_string(), "image"),
            ("https://cdn.io/v/a.mp4".to_string(), "video"),
            ("https://mmbiz.qpic.cn/mmbiz_jpg/abc/0?wx_fmt=jpeg".to_string(), "image"),
        ]);
        assert!(media_filename("https://x.cn/p/1.JPG?x=1", "image").ends_with("-1.JPG"));
        assert!(media_filename("https://mmbiz.qpic.cn/mmbiz_jpg/abc/0?wx_fmt=jpeg", "image").ends_with("-0.jpg"));
        assert!(media_filename("https://cdn.io/", "video").ends_with("-media.mp4"));
    }

    #[test]
    /// 表头筛选：非法字段名与未知操作丢掉；包含 / 等于 / 范围拼成参数化 SQL
    fn parses_and_builds_filters() {
        let f = parse_filters(r#"[{"field":"author","op":"eq","value":"我系二白"},{"field":"like_count","op":"gte","value":100},
            {"field":"x') OR 1=1 --","op":"eq","value":1},{"field":"title","op":"drop","value":1},{"field":"ip_region","op":"like","value":"东"}]"#);
        assert_eq!(f.iter().map(|x| x.field.as_str()).collect::<Vec<_>>(), ["author", "like_count", "ip_region"]);
        let (mut sql, mut args) = (String::new(), vec![]);
        for x in &f {
            push_filter(&format!("json_extract(data, '$.{}')", x.field), x, &mut sql, &mut args);
        }
        assert!(sql.contains("CAST(json_extract(data, '$.like_count') AS REAL) >= ?") && sql.contains("LIKE ? ESCAPE"), "{sql}");
        assert_eq!(args.len(), 3);
    }

    /// 搜的是记录里的文字，字段名、网页排版代码、图片网址不算；列表、总数、全局搜索同一条规则（TC-ING-77），写没写进搜索索引都一样
    #[test]
    fn keyword_matches_text_not_markup() {
        let dir = std::env::temp_dir().join(format!("nuttle-kw-{}", std::process::id()));
        let _rm = TempDir(dir.clone());
        let app = open(dir).unwrap();
        let db = app.db();
        let d = json!({ "title": "露营 50%_off", "content": "带 Style 的正文，他说\"好\"，放在 C:\\资料", "html": "<section class=\"rich\">带 Style 的正文</section>", "url": "https://a.cn/p/77",
            "cover": "https://img.cn/pic.jpg", "tags": ["户外"], "note_type": "normal", "user_id": "u_88test", "price": 2980, "desc": "https://b.cn/9 这家不错" });
        let add = |kind: &str, id: i64, d: &Value| db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('x',?1,?2,'s',?3,?2,?2)", rusqlite::params![kind, id, d.to_string()]).unwrap();
        add("post", 1, &d);
        let all = [
            ("content", 0), ("section", 0), ("rich", 0), ("img.cn", 0), ("normal", 0), ("88test", 0), ("298", 0), ("\"title\"", 0), ("50%xoff", 0),
            ("style", 1), ("露营", 1), ("50%_off", 1), ("a.cn/p/77", 1), ("户外", 1), ("u_88test", 1), ("2980", 1), ("说\"好\"", 1), ("c:\\资料", 1), ("这家不错", 1),
        ];
        for _ in 0..2 {
            for (kw, n) in all {
                assert_eq!(count_entities_by(&db, "", "", "s", kw, "", &[]).unwrap(), n, "总数：{kw}");
                assert_eq!(entity_ids(&db, "s", kw, "", &[], "", true).unwrap().len() as i64, n, "列表：{kw}");
                assert_eq!(crate::api::find_rows(&db, kw).unwrap().len() as i64, n, "全局搜索：{kw}");
            }
            while crate::find::fill(&db).unwrap() > 0 {}
        }
        for i in 2..32 {
            add(if i % 2 == 0 { "message" } else { "post" }, i, &json!({ "content": "露营", "create_time": 100 - i }));
        }
        let ids = entity_ids(&db, "s", "露营", "", &[], "", true).unwrap();
        let shown: Vec<String> = entity_at(&db, &ids[..3]).unwrap().iter().map(|r| r["id"].as_str().unwrap().into()).collect();
        assert_eq!((ids.len(), shown), (31, vec!["31".to_string(), "30".into(), "29".into()]), "最近看到的在前，翻页按同一次序");
        db.execute_batch("PRAGMA analysis_limit=400; PRAGMA optimize=0x10002;").unwrap(); // 和下次启动时一样，先补齐统计
        add_index(&db, &["idx_ent_col", "entities(source)", "source<>''", ""]).unwrap(); // 以前的定义
        for x in LATE {
            assert!(!index_ready(&db, x).unwrap(), "{} 要建", x[0]);
            add_index(&db, x).unwrap();
            assert!(index_ready(&db, x).unwrap(), "{} 按现在的定义建好", x[0]);
        }
        assert_eq!(count(&db, "SELECT COUNT(*) FROM sqlite_stat1 WHERE idx IN ('idx_ent_col', 'idx_msg_chat')", []).unwrap(), 2, "索引和统计一起建");
        let page = |by: &str, desc: bool| query_entities_by(&db, "", "", "s", "", "", &[], by, desc, 2, 1).unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!((page("create_time", true), page("create_time", false)), (vec!["3".to_string(), "4".into()], vec!["31".to_string(), "30".into()]), "按发布时间排，第 2、3 条");
        for (f, own) in [("create_time", true), ("title", true), ("author", true), ("", false), ("like_count", false)] {
            let plan: String = db.query_row(&cols(format!("EXPLAIN QUERY PLAN SELECT e.rowid FROM entities e WHERE 1=1 AND source = 's'{}", entity_order(f, true))), [], |r| r.get(3)).unwrap();
            assert_eq!((plan.contains("COVERING INDEX idx_ent_col"), plan.contains("idx_ent_col")), (own, own), "按「{f}」排：{plan}");
        }
        let hits: Vec<String> = crate::api::find_rows(&db, "露营").unwrap().iter().map(|r| r["id"].as_str().unwrap().into()).collect();
        assert_eq!((hits.len(), hits[0].as_str(), hits[15].as_str(), hits[16].as_str()), (26, "31", "1", "2"), "内容在前，按最近看到；消息最多 10 条，按发送时间");
    }

    /// 够数就停，和整张表排出来的一条不差：不漏、不重，同一秒的也不乱序。写进索引一半、全写进去各比一遍
    #[test]
    fn search_stops_early_and_equals_one_full_sort() {
        let dir = std::env::temp_dir().join(format!("nuttle-find-{}", std::process::id()));
        let _rm = TempDir(dir.clone());
        let app = open(dir).unwrap();
        let db = app.db();
        db.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<3000)
             INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen)
             SELECT 'x', CASE WHEN i%3=0 THEN 'message' ELSE 'post' END, i, 's',
                    json_object('content', CASE WHEN i%50=0 THEN '很少' WHEN i%4=0 THEN '常见' ELSE '别的' END, 'create_time', i*7919%1000),
                    1, i*7919%700 FROM n",
        )
        .unwrap();
        crate::find::fill(&db).unwrap();
        for (kw, n) in [("常见", 30), ("很少", 30), ("没有", 0), ("常见", 30), ("很少", 30)] {
            let mut want: Vec<String> = vec![];
            for rest in ["kind<>'message' ORDER BY last_seen DESC, rowid LIMIT 20", "kind='message' ORDER BY json_extract(data,'$.create_time') DESC, rowid LIMIT 10"] {
                let mut st = db.prepare(&format!("SELECT id FROM entities WHERE json_extract(data,'$.content')=?1 AND {rest}")).unwrap();
                want.extend(st.query_map([kw], |r| r.get(0)).unwrap().map(Result::unwrap));
            }
            let got: Vec<String> = crate::api::find_rows(&db, kw).unwrap().iter().map(|r| r["id"].as_str().unwrap().into()).collect();
            assert_eq!(got, want, "{kw}");
            assert_eq!(got.len(), n, "{kw}");
            if kw == "没有" {
                while crate::find::fill(&db).unwrap() > 0 {}
            }
        }
    }

    #[test]
    /// 数据页概览条点柱子：`_first_seen` 按进库那一天筛，不走 data 里的字段
    fn filters_by_first_seen_day() {
        let dir = std::env::temp_dir().join(format!("nuttle-day-{}", std::process::id()));
        let _rm = TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let app = open(dir).unwrap();
        let db = app.db();
        for (id, t) in [("a", 1_000_000), ("b", 1_000_000 + 86_400)] {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES ('x','note',?1,'s','{}',?2,?2)", rusqlite::params![id, t]).unwrap();
        }
        let f = parse_filters(r#"[{"field":"_first_seen","op":"day","value":1000000}]"#);
        assert_eq!(f.len(), 1);
        assert_eq!(count_entities_by(&db, "", "", "s", "", "", &f).unwrap(), 1, "只算那一天进来的");
        let k = parse_filters(r#"[{"field":"_keys","op":"eq","value":["x/note/a","x/note/没有这条","没有斜杠"]}]"#);
        assert_eq!(count_entities_by(&db, "", "", "s", "", "", &k).unwrap(), 1, "按编号只取库里有的");
    }

    #[test]
    fn snippet_and_cover_file_handle_hostile_input() {
        // İ 小写后变两个字符：以前偏移错位，命中在末尾时 panic
        let body = format!("{}needle", "İ".repeat(80));
        assert!(snippet(&body, "NEEDLE", 5).ends_with("needle"));
        let d = std::path::Path::new("covers");
        assert_eq!(cover_file(d, r"..\..\x"), d.join("x.jpg"));
        assert_eq!(cover_file(d, "a1_b-2"), d.join("a1_b-2.jpg"));
    }

    #[test]
    fn dig_and_url() {
        let v = json!({"a": {"b": [10, {"c": 2980}]}, "p": "x/y"});
        assert_eq!(dig(&v, "a.b.1.c/100"), json!(29.8));
        assert_eq!(dig(&v, "a.b.0"), json!(10));
        assert_eq!(dig(&v, "a.zz"), Value::Null);
        assert_eq!(dig(&v, "p"), json!("x/y"));
        // 条目路径指向单个对象：当作一条
        let mut cfg = Obj::new();
        cfg.insert("item_path".into(), json!(""));
        cfg.insert("fields".into(), json!(r#"{"id":"a.b.1.c","p":"p"}"#));
        assert_eq!(config_extract(&cfg, &v).len(), 1);
        // 两个字段相除；除数是 0 或取不到时为空
        let r = json!({"v": 300, "f": 7, "z": 0});
        assert_eq!(dig(&r, "v/f"), json!(42.86));
        assert!(dig(&r, "v/z").is_null() && dig(&r, "v/none").is_null());
        assert_eq!(dig(&r, "v/100"), json!(3.0));
        assert_eq!(split_url("https://h.test/a/b?x=1#f"), ("h.test".into(), "/a/b".into()));
        assert_eq!(split_url("https://h.test?x"), ("h.test".into(), "/".into()));
        assert_eq!(split_url("junk"), ("".into(), "junk".into()));
        assert_eq!(like("a_b%"), "%a\\_b\\%%");
    }

    #[test]
    fn template_fields_build_links_or_nothing() {
        let it = json!({"id": 42, "user": {"name": "ann"}});
        let ctx: Obj = [("host".to_string(), json!("www.amazon.co.uk"))].into_iter().collect();
        assert_eq!(fill("https://x.com/{user.name}/status/{id}", &it, &ctx), json!("https://x.com/ann/status/42"));
        assert_eq!(fill("https://{$host}/dp/{id}", &it, &ctx), json!("https://www.amazon.co.uk/dp/42"));
        let ctx2: Obj = [("q".to_string(), query_obj("note_id=1&xsec_token=AB%3D&x=#f"))].into_iter().collect();
        assert_eq!(fill("https://h/explore/{id}?xsec_token={$q.xsec_token}", &it, &ctx2), json!("https://h/explore/42?xsec_token=AB%3D"));
        // 缺字段时不拼半截链接
        assert_eq!(fill("https://x.com/{user.missing}/status/{id}", &it, &ctx), Value::Null);
        let mut cfg = Obj::new();
        cfg.insert("item_path".into(), json!(""));
        cfg.insert("fields".into(), json!(r#"{"id":"id","url":"=https://h.test/p/{id}"}"#));
        assert_eq!(config_extract(&cfg, &it)[0]["url"], json!("https://h.test/p/42"));
    }
}
