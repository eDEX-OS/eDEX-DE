//! The texts cache: `<state>/texts.sqlite` (0600). Conversations, messages and attachment
//! metadata per source (`google` | `phone`: their ids are unrelated), keyed by id, so a message
//! appears once and a status update replaces it. `texts.conversations` / `texts.messages` answer
//! from here at once; the sources refresh it in the background.
//!
//! History paging needs to know whether the cache holds a contiguous run: every message carries
//! `chain` = "the message just older than me (in this conversation) is cached too, or I am the
//! first one". Pages fetched from a source set it; a page served from the cache must be chained
//! all the way down, otherwise the source is asked.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use crate::texts_source::{Attachment, Conversation, Msg, Reaction, SourceKind};

pub struct Cache {
    db: Connection,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS conversations(
  source TEXT NOT NULL, id TEXT NOT NULL, name TEXT NOT NULL DEFAULT '', snippet TEXT NOT NULL DEFAULT '',
  time INTEGER NOT NULL DEFAULT 0, unread INTEGER NOT NULL DEFAULT 0, rcs INTEGER NOT NULL DEFAULT 0,
  grp INTEGER NOT NULL DEFAULT 0, addresses TEXT NOT NULL DEFAULT '[]', names TEXT NOT NULL DEFAULT '[]',
  PRIMARY KEY(source, id));
CREATE TABLE IF NOT EXISTS messages(
  source TEXT NOT NULL, id TEXT NOT NULL, conversation TEXT NOT NULL, tmp_id TEXT NOT NULL DEFAULT '',
  from_me INTEGER NOT NULL DEFAULT 0, sender TEXT NOT NULL DEFAULT '', sender_name TEXT NOT NULL DEFAULT '',
  text TEXT NOT NULL DEFAULT '', time INTEGER NOT NULL DEFAULT 0, ts INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL DEFAULT '', reactions TEXT NOT NULL DEFAULT '[]', chain INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(source, id));
CREATE INDEX IF NOT EXISTS messages_by_time ON messages(source, conversation, time, id);
CREATE TABLE IF NOT EXISTS attachments(
  source TEXT NOT NULL, id TEXT NOT NULL, message TEXT NOT NULL, idx INTEGER NOT NULL DEFAULT 0,
  mime TEXT NOT NULL DEFAULT '', size INTEGER NOT NULL DEFAULT 0, name TEXT NOT NULL DEFAULT '',
  path TEXT, key TEXT,
  PRIMARY KEY(source, id));
CREATE INDEX IF NOT EXISTS attachments_by_message ON attachments(source, message);
CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v TEXT NOT NULL);
";

/// What an upsert changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upsert {
    New,
    Changed,
    Same,
}

/// A page from the cache.
#[derive(Debug, Clone, Default)]
pub struct CachedPage {
    /// Oldest first.
    pub messages: Vec<Msg>,
    pub more: bool,
}

impl Cache {
    pub fn open(path: &Path) -> anyhow::Result<Cache> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let db = Connection::open(path)?;
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        db.execute_batch(SCHEMA)?;
        Ok(Cache { db })
    }

    pub fn memory() -> Cache {
        let db = Connection::open_in_memory().expect("sqlite");
        db.execute_batch(SCHEMA).expect("schema");
        Cache { db }
    }

    pub fn meta(&self, k: &str) -> Option<String> {
        self.db
            .query_row("SELECT v FROM meta WHERE k=?1", [k], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_meta(&self, k: &str, v: &str) {
        let _ = self.db.execute(
            "INSERT INTO meta(k,v) VALUES(?1,?2) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
            params![k, v],
        );
    }

    // -- conversations ------------------------------------------------------------------------

    pub fn conversations(&self, src: SourceKind, limit: u32) -> Vec<Conversation> {
        let mut st = self
            .db
            .prepare_cached(
                "SELECT id,name,snippet,time,unread,rcs,grp,addresses,names FROM conversations
                 WHERE source=?1 ORDER BY time DESC, id LIMIT ?2",
            )
            .expect("sql");
        st.query_map(params![src.as_str(), limit], conv_row)
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub fn conversation(&self, src: SourceKind, id: &str) -> Option<Conversation> {
        self.db
            .query_row(
                "SELECT id,name,snippet,time,unread,rcs,grp,addresses,names FROM conversations
                 WHERE source=?1 AND id=?2",
                params![src.as_str(), id],
                conv_row,
            )
            .optional()
            .ok()
            .flatten()
    }

    /// Store conversations; true when anything changed.
    pub fn put_conversations(&mut self, src: SourceKind, items: &[Conversation]) -> bool {
        let tx = self.db.transaction().expect("tx");
        let mut changed = false;
        for c in items {
            let before = tx
                .query_row(
                    "SELECT id,name,snippet,time,unread,rcs,grp,addresses,names FROM conversations
                     WHERE source=?1 AND id=?2",
                    params![src.as_str(), c.id],
                    conv_row,
                )
                .optional()
                .ok()
                .flatten();
            if before.as_ref() == Some(c) {
                continue;
            }
            changed = true;
            let _ = tx.execute(
                "INSERT INTO conversations(source,id,name,snippet,time,unread,rcs,grp,addresses,names)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
                 ON CONFLICT(source,id) DO UPDATE SET name=excluded.name, snippet=excluded.snippet,
                   time=excluded.time, unread=excluded.unread, rcs=excluded.rcs, grp=excluded.grp,
                   addresses=excluded.addresses, names=excluded.names",
                params![
                    src.as_str(),
                    c.id,
                    c.name,
                    c.snippet,
                    c.time,
                    c.unread,
                    c.rcs,
                    c.group,
                    serde_json::to_string(&c.addresses).unwrap_or_default(),
                    serde_json::to_string(&c.names).unwrap_or_default(),
                ],
            );
        }
        let _ = tx.commit();
        changed
    }

    pub fn mark_read(&self, src: SourceKind, conv: &str) {
        let _ = self.db.execute(
            "UPDATE conversations SET unread=0 WHERE source=?1 AND id=?2",
            params![src.as_str(), conv],
        );
    }

    /// A live message moves its conversation up (snippet, time, unread).
    fn touch_conversation(&self, src: SourceKind, m: &Msg, new: bool) {
        let snippet = if m.text.is_empty() && !m.attachments.is_empty() {
            "attachment".to_string()
        } else {
            m.text.clone()
        };
        let unread = (new && !m.from_me) as i64;
        let _ = self.db.execute(
            "INSERT INTO conversations(source,id,name,snippet,time,unread) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(source,id) DO UPDATE SET
               snippet=CASE WHEN excluded.time>=time THEN excluded.snippet ELSE snippet END,
               time=MAX(time, excluded.time), unread=unread+excluded.unread,
               name=CASE WHEN name='' THEN excluded.name ELSE name END",
            params![src.as_str(), m.conversation, m.conversation_name, snippet, m.time, unread],
        );
    }

    // -- messages -----------------------------------------------------------------------------

    fn upsert(tx: &Connection, src: SourceKind, m: &Msg, chain: bool) -> Upsert {
        let s = src.as_str();
        let old = select_message(tx, src, &m.id);
        // Our own send seen first under its temporary id: one entry, the real id.
        if !m.tmp_id.is_empty() && m.tmp_id != m.id {
            let _ = tx.execute(
                "DELETE FROM messages WHERE source=?1 AND id=?2",
                params![s, m.tmp_id],
            );
            let _ = tx.execute(
                "DELETE FROM messages WHERE source=?1 AND tmp_id=?2 AND id<>?3",
                params![s, m.tmp_id, m.id],
            );
        }
        let _ = tx.execute(
            "INSERT INTO messages(source,id,conversation,tmp_id,from_me,sender,sender_name,text,time,ts,status,reactions,chain)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(source,id) DO UPDATE SET conversation=excluded.conversation,
               tmp_id=CASE WHEN excluded.tmp_id<>'' THEN excluded.tmp_id ELSE tmp_id END,
               from_me=excluded.from_me, sender=excluded.sender,
               sender_name=CASE WHEN excluded.sender_name<>'' THEN excluded.sender_name ELSE sender_name END,
               text=excluded.text, time=excluded.time, ts=excluded.ts, status=excluded.status,
               reactions=excluded.reactions, chain=MAX(chain, excluded.chain)",
            params![
                s,
                m.id,
                m.conversation,
                m.tmp_id,
                m.from_me,
                m.sender,
                m.sender_name,
                m.text,
                m.time,
                m.ts,
                m.status,
                serde_json::to_string(&m.reactions).unwrap_or_default(),
                chain,
            ],
        );
        for (i, a) in m.attachments.iter().enumerate() {
            if a.id.is_empty() {
                continue;
            }
            let _ = tx.execute(
                "INSERT INTO attachments(source,id,message,idx,mime,size,name,path,key)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
                 ON CONFLICT(source,id) DO UPDATE SET message=excluded.message, idx=excluded.idx,
                   mime=excluded.mime, size=excluded.size, name=excluded.name,
                   path=COALESCE(path, excluded.path), key=COALESCE(excluded.key, key)",
                params![
                    s,
                    a.id,
                    m.id,
                    i as i64,
                    a.mime,
                    a.size as i64,
                    a.name,
                    a.path,
                    a.key
                ],
            );
        }
        match old {
            None => Upsert::New,
            Some(o) => {
                let mut cmp = o.clone();
                cmp.tmp_id = m.tmp_id.clone();
                cmp.conversation_name = m.conversation_name.clone();
                if m.sender_name.is_empty() {
                    cmp.sender_name.clear();
                }
                let mut mm = m.clone();
                for a in mm.attachments.iter_mut() {
                    a.path = None;
                    a.key = None;
                }
                for a in cmp.attachments.iter_mut() {
                    a.path = None;
                    a.key = None;
                }
                if cmp == mm {
                    Upsert::Same
                } else {
                    Upsert::Changed
                }
            }
        }
    }

    /// A live message (event): stored or replaced; its conversation moves up.
    pub fn put_message(&mut self, src: SourceKind, m: &Msg) -> Upsert {
        let r = Cache::upsert(&self.db, src, m, false);
        if r != Upsert::Same {
            self.touch_conversation(src, m, r == Upsert::New);
        }
        r
    }

    /// A page from a source: contiguous history, newest-first or not. `anchor` is the message
    /// the page was fetched before (it now chains onto the page); `more == false` means the page
    /// reaches the first message. Returns whether anything changed.
    pub fn put_page(
        &mut self,
        src: SourceKind,
        conv: &str,
        msgs: &[Msg],
        more: bool,
        anchor: Option<&str>,
    ) -> bool {
        let mut sorted: Vec<&Msg> = msgs.iter().collect();
        sorted.sort_by(|a, b| (a.time, &a.id).cmp(&(b.time, &b.id)));
        let tx = self.db.transaction().expect("tx");
        let mut changed = false;
        for (i, m) in sorted.iter().enumerate() {
            let chain = i > 0 || !more;
            changed |= Cache::upsert(&tx, src, m, chain) != Upsert::Same;
        }
        if let Some(a) = anchor {
            if !sorted.is_empty() || !more {
                let _ = tx.execute(
                    "UPDATE messages SET chain=1 WHERE source=?1 AND id=?2 AND conversation=?3",
                    params![src.as_str(), a, conv],
                );
            }
        }
        let _ = tx.commit();
        changed
    }

    pub fn message(&self, src: SourceKind, id: &str) -> Option<Msg> {
        select_message(&self.db, src, id)
    }

    /// The newest message of a conversation (read sync).
    pub fn newest(&self, src: SourceKind, conv: &str) -> Option<Msg> {
        let id: Option<String> = self
            .db
            .query_row(
                "SELECT id FROM messages WHERE source=?1 AND conversation=?2
                 ORDER BY time DESC, id DESC LIMIT 1",
                params![src.as_str(), conv],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        id.and_then(|id| self.message(src, &id))
    }

    /// The oldest cached message at or after the boundary `(time, id)`: the one a page
    /// "before" it continues from.
    pub fn boundary(&self, src: SourceKind, conv: &str, time: i64, id: &str) -> Option<Msg> {
        let found: Option<String> = self
            .db
            .query_row(
                "SELECT id FROM messages WHERE source=?1 AND conversation=?2 AND (time>?3 OR (time=?3 AND id>=?4))
                 ORDER BY time, id LIMIT 1",
                params![src.as_str(), conv, time, id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        found.and_then(|id| self.message(src, &id))
    }

    /// Up to `limit` messages older than `before` (`(time, id)`; `None` = the newest). Without
    /// `before` whatever is cached comes back (`None` only when nothing is); with it, only a page
    /// the cache knows to be contiguous (else `None`: ask the source).
    pub fn page(
        &self,
        src: SourceKind,
        conv: &str,
        before: Option<(i64, &str)>,
        limit: u32,
    ) -> Option<CachedPage> {
        let (t, id) = before.unwrap_or((i64::MAX, ""));
        let mut st = self
            .db
            .prepare_cached(
                "SELECT id, chain FROM messages WHERE source=?1 AND conversation=?2 AND (time<?3 OR (time=?3 AND id<?4))
                 ORDER BY time DESC, id DESC LIMIT ?5",
            )
            .expect("sql");
        let rows: Vec<(String, bool)> = st
            .query_map(params![src.as_str(), conv, t, id, limit], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map(|r| r.flatten().collect())
            .unwrap_or_default();
        let full = rows.len() as u32 >= limit;
        let last_chained = rows.last().map(|r| r.1);
        if before.is_some() {
            // The boundary message must chain onto the first row (when the boundary is past
            // everything cached there is none), each row onto the next.
            if let Some(b) = self.boundary(src, conv, t, id) {
                let boundary_chain: bool = self
                    .db
                    .query_row(
                        "SELECT chain FROM messages WHERE source=?1 AND id=?2",
                        params![src.as_str(), b.id],
                        |r| r.get(0),
                    )
                    .ok()?;
                if !boundary_chain {
                    return None;
                }
            } else if rows.is_empty() {
                return None;
            }
            let n = rows.len();
            if rows.iter().take(n.saturating_sub(1)).any(|r| !r.1) {
                return None;
            }
            if !full && last_chained == Some(false) {
                return None;
            }
        } else if rows.is_empty() {
            return None;
        }
        let mut messages: Vec<Msg> = rows
            .iter()
            .filter_map(|(id, _)| self.message(src, id))
            .collect();
        messages.reverse();
        // Fewer than asked and the oldest chains to nothing older: the start of history.
        let more = full || last_chained != Some(true);
        Some(CachedPage { messages, more })
    }

    // -- attachments --------------------------------------------------------------------------

    /// An attachment by id: its message and metadata (with the key, for downloading).
    pub fn attachment(&self, src: SourceKind, id: &str) -> Option<(String, Attachment)> {
        self.db
            .query_row(
                "SELECT message,id,mime,size,name,path,key FROM attachments WHERE source=?1 AND id=?2",
                params![src.as_str(), id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        Attachment {
                            id: r.get(1)?,
                            mime: r.get(2)?,
                            size: r.get::<_, i64>(3)? as u64,
                            name: r.get(4)?,
                            path: r.get(5)?,
                            key: r.get(6)?,
                        },
                    ))
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_attachment_path(&self, src: SourceKind, id: &str, path: &str) {
        let _ = self.db.execute(
            "UPDATE attachments SET path=?3 WHERE source=?1 AND id=?2",
            params![src.as_str(), id, path],
        );
    }
}

fn conv_row(r: &rusqlite::Row) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        id: r.get(0)?,
        name: r.get(1)?,
        snippet: r.get(2)?,
        time: r.get(3)?,
        unread: r.get::<_, i64>(4)? as u32,
        rcs: r.get(5)?,
        group: r.get(6)?,
        addresses: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
        names: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
    })
}

fn select_message(db: &Connection, src: SourceKind, id: &str) -> Option<Msg> {
    let mut m = db
        .query_row(
            "SELECT id,tmp_id,conversation,from_me,sender,sender_name,text,time,ts,status,reactions
             FROM messages WHERE source=?1 AND id=?2",
            params![src.as_str(), id],
            |r| {
                Ok(Msg {
                    id: r.get(0)?,
                    tmp_id: r.get(1)?,
                    conversation: r.get(2)?,
                    from_me: r.get(3)?,
                    sender: r.get(4)?,
                    sender_name: r.get(5)?,
                    text: r.get(6)?,
                    time: r.get(7)?,
                    ts: r.get(8)?,
                    status: r.get(9)?,
                    reactions: serde_json::from_str::<Vec<Reaction>>(&r.get::<_, String>(10)?)
                        .unwrap_or_default(),
                    attachments: vec![],
                    conversation_name: String::new(),
                })
            },
        )
        .optional()
        .ok()
        .flatten()?;
    let mut st = db
        .prepare_cached(
            "SELECT id,mime,size,name,path,key FROM attachments WHERE source=?1 AND message=?2 ORDER BY idx",
        )
        .ok()?;
    m.attachments = st
        .query_map(params![src.as_str(), id], |r| {
            Ok(Attachment {
                id: r.get(0)?,
                mime: r.get(1)?,
                size: r.get::<_, i64>(2)? as u64,
                name: r.get(3)?,
                path: r.get(4)?,
                key: r.get(5)?,
            })
        })
        .map(|r| r.flatten().collect())
        .unwrap_or_default();
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use SourceKind::*;

    fn msg(id: &str, t: i64) -> Msg {
        Msg {
            id: id.into(),
            conversation: "c".into(),
            text: format!("text {id}"),
            time: t,
            ts: t * 1000,
            status: "received".into(),
            ..Default::default()
        }
    }

    #[test]
    fn dedupe_and_status_replace() {
        let mut c = Cache::memory();
        let mut m = msg("m1", 10);
        m.status = "sending".into();
        assert_eq!(c.put_message(Google, &m), Upsert::New);
        assert_eq!(c.put_message(Google, &m), Upsert::Same);
        m.status = "delivered".into();
        assert_eq!(c.put_message(Google, &m), Upsert::Changed);
        assert_eq!(c.message(Google, "m1").unwrap().status, "delivered");
        // Same id from the other source is another message.
        assert_eq!(c.put_message(Phone, &m), Upsert::New);
        // Our own send: first the temporary id, then the real one → one entry.
        let mut tmp = msg("tmp_1", 20);
        tmp.from_me = true;
        c.put_message(Google, &tmp);
        let mut real = msg("real", 20);
        real.tmp_id = "tmp_1".into();
        real.from_me = true;
        c.put_message(Google, &real);
        let page = c.page(Google, "c", None, 10).unwrap();
        let ids: Vec<&str> = page.messages.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["m1", "real"]);
        // The conversation moved up with one unread (m1; ours don't count).
        let conv = c.conversation(Google, "c").unwrap();
        assert_eq!(conv.unread, 1);
        assert_eq!(conv.snippet, "text real");
        c.mark_read(Google, "c");
        assert_eq!(c.conversation(Google, "c").unwrap().unread, 0);
    }

    #[test]
    fn attachments_keep_their_local_path() {
        let mut c = Cache::memory();
        let mut m = msg("m1", 10);
        m.attachments.push(Attachment {
            id: "a1".into(),
            mime: "image/jpeg".into(),
            size: 3,
            name: "p.jpg".into(),
            path: None,
            key: Some("a2V5".into()),
        });
        c.put_message(Google, &m);
        c.set_attachment_path(Google, "a1", "/x/attachments/g_a1.jpg");
        // A status update without the path keeps it.
        m.status = "read".into();
        assert_eq!(c.put_message(Google, &m), Upsert::Changed);
        let got = c.message(Google, "m1").unwrap();
        assert_eq!(
            got.attachments[0].path.as_deref(),
            Some("/x/attachments/g_a1.jpg")
        );
        let (owner, a) = c.attachment(Google, "a1").unwrap();
        assert_eq!(owner, "m1");
        assert_eq!(a.key.as_deref(), Some("a2V5"));
        let json = serde_json::to_value(&got).unwrap();
        assert_eq!(json["attachments"][0]["path"], "/x/attachments/g_a1.jpg");
        assert!(json["attachments"][0].get("key").is_none());
    }

    #[test]
    fn paging_from_the_cache_only_when_contiguous() {
        let mut c = Cache::memory();
        // Newest page of 3 from the source (more history exists): m7..m9.
        let p1: Vec<Msg> = (7..=9).map(|i| msg(&format!("m{i}"), i * 10)).collect();
        c.put_page(Google, "c", &p1, true, None);
        let newest = c.page(Google, "c", None, 3).unwrap();
        assert_eq!(newest.messages.len(), 3);
        assert!(newest.more);
        // Before m7: m7 does not chain to anything yet → ask the source.
        assert!(c.page(Google, "c", Some((70, "m7")), 3).is_none());
        // The source answers m4..m6 (more exists), fetched before m7.
        let p2: Vec<Msg> = (4..=6).map(|i| msg(&format!("m{i}"), i * 10)).collect();
        c.put_page(Google, "c", &p2, true, Some("m7"));
        let back = c.page(Google, "c", Some((70, "m7")), 3).unwrap();
        let ids: Vec<&str> = back.messages.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["m4", "m5", "m6"]);
        assert!(back.more);
        // Paging by time only (ms) works the same.
        assert_eq!(
            c.page(Google, "c", Some((70, "")), 3)
                .unwrap()
                .messages
                .len(),
            3
        );
        // A page that would cross the unchained m4 is not served from the cache.
        assert!(c.page(Google, "c", Some((60, "m6")), 3).is_none());
        // The start of history: m1..m3, no more.
        let p3: Vec<Msg> = (1..=3).map(|i| msg(&format!("m{i}"), i * 10)).collect();
        c.put_page(Google, "c", &p3, false, Some("m4"));
        let all = c.page(Google, "c", Some((40, "m4")), 10).unwrap();
        assert_eq!(all.messages.len(), 3);
        assert!(!all.more, "the first message is cached");
        let whole = c.page(Google, "c", Some((100, "")), 20).unwrap();
        assert_eq!(whole.messages.len(), 9);
        assert!(!whole.more);
        // A live message does not claim its predecessor: paging below it asks the source.
        c.put_message(Google, &msg("m11", 110));
        assert!(c.page(Google, "c", Some((120, "")), 2).is_none());
        // Until a refresh of the newest page chains it.
        let p4: Vec<Msg> = [9, 11]
            .iter()
            .map(|i| msg(&format!("m{i}"), i * 10))
            .collect();
        c.put_page(Google, "c", &p4, true, None);
        assert_eq!(
            c.page(Google, "c", Some((120, "")), 2)
                .unwrap()
                .messages
                .len(),
            2
        );
    }

    #[test]
    fn survives_reopening() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("texts.sqlite");
        {
            let mut c = Cache::open(&path).unwrap();
            c.put_conversations(
                Phone,
                &[Conversation {
                    id: "7".into(),
                    name: "Sam".into(),
                    time: 5,
                    ..Default::default()
                }],
            );
            c.put_message(Phone, &msg("sms:1", 5));
            c.set_meta("source", "phone");
        }
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let c = Cache::open(&path).unwrap();
        assert_eq!(c.conversations(Phone, 10)[0].name, "Sam");
        assert!(c.message(Phone, "sms:1").is_some());
        assert_eq!(c.meta("source").as_deref(), Some("phone"));
        assert!(c.conversations(Google, 10).is_empty());
    }
}
