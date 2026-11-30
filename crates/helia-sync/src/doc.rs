//! The workspace document: one Loro document for a whole project tree.
//!
//! - Root map `tree`: entry key -> `T\t<path>` (a text file) or
//!   `B\t<hash>\t<size>\t<path>` (a binary file, synced by BLAKE3 hash).
//! - Root text `t:<key>`: the content of a text entry. Root containers are
//!   identified by name, so two devices creating the same file refer to the
//!   same container and their edits merge.
//! - Root map `peers`: Loro peer id -> device name, to say who changed what.
//!
//! An entry's key is stable across moves: a `.hel` file is keyed by its stem
//! (its helia ID, which directories do not affect), any other file by its
//! path. Moving `entries/a/x.hel` to `entries/b/x.hel` changes only the
//! path in `tree`, so an edit made concurrently on another device still lands.

use loro::{LoroDoc, LoroText, LoroValue, ValueOrContainer};

/// What `tree` says about one entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Text { path: String },
    Blob { path: String, hash: String, size: u64 },
}

impl Entry {
    pub fn path(&self) -> &str {
        match self {
            Entry::Text { path } | Entry::Blob { path, .. } => path,
        }
    }

    fn encode(&self) -> String {
        match self {
            Entry::Text { path } => format!("T\t{path}"),
            Entry::Blob { path, hash, size } => format!("B\t{hash}\t{size}\t{path}"),
        }
    }

    fn decode(s: &str) -> Option<Entry> {
        let mut it = s.splitn(4, '\t');
        match it.next()? {
            "T" => Some(Entry::Text { path: s.get(2..)?.to_string() }),
            "B" => {
                let hash = it.next()?.to_string();
                let size = it.next()?.parse().ok()?;
                let path = it.next()?.to_string();
                Some(Entry::Blob { path, hash, size })
            }
            _ => None,
        }
    }
}

/// The stable key of the file at `path` (relative, `/`-separated).
pub fn key_for(path: &str) -> String {
    if let Some(stem) = path.strip_suffix(".hel") {
        let stem = stem.rsplit('/').next().unwrap_or(stem);
        return format!("e:{stem}");
    }
    format!("p:{path}")
}

fn text_name(key: &str) -> String {
    let mut s = String::from("t:");
    for c in key.chars() {
        match c {
            '/' => s.push_str("%2F"),
            '%' => s.push_str("%25"),
            '\0' => s.push_str("%00"),
            c => s.push(c),
        }
    }
    s
}

/// The entry key of a text container's root name (the inverse of the
/// naming above), for change events.
pub fn key_of_text_name(name: &str) -> Option<String> {
    let rest = name.strip_prefix("t:")?;
    Some(rest.replace("%2F", "/").replace("%00", "\0").replace("%25", "%"))
}

/// The project document.
pub struct Workspace {
    pub doc: LoroDoc,
}

impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}

impl Workspace {
    pub fn new() -> Workspace {
        Workspace { doc: LoroDoc::new() }
    }

    pub fn from_doc(doc: LoroDoc) -> Workspace {
        Workspace { doc }
    }

    pub fn text(&self, key: &str) -> LoroText {
        self.doc.get_text(text_name(key).as_str())
    }

    pub fn entry(&self, key: &str) -> Option<Entry> {
        match self.doc.get_map("tree").get(key)? {
            ValueOrContainer::Value(LoroValue::String(s)) => Entry::decode(&s),
            _ => None,
        }
    }

    pub fn set_entry(&self, key: &str, e: &Entry) {
        if self.entry(key).as_ref() != Some(e) {
            let _ = self.doc.get_map("tree").insert(key, e.encode());
        }
    }

    pub fn remove_entry(&self, key: &str) {
        let _ = self.doc.get_map("tree").delete(key);
    }

    /// Every entry, by key.
    pub fn entries(&self) -> Vec<(String, Entry)> {
        let mut out = Vec::new();
        self.doc.get_map("tree").for_each(|k, v| {
            if let ValueOrContainer::Value(LoroValue::String(s)) = v
                && let Some(e) = Entry::decode(&s)
            {
                out.push((k.to_string(), e));
            }
        });
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// The content of a text entry.
    pub fn text_of(&self, key: &str) -> String {
        self.text(key).to_string()
    }

    /// Record which device a peer id belongs to.
    pub fn name_peer(&self, device: &str) {
        let peers = self.doc.get_map("peers");
        let id = self.doc.peer_id().to_string();
        let known =
            matches!(peers.get(&id), Some(ValueOrContainer::Value(LoroValue::String(ref s))) if s.as_str() == device);
        if !known {
            let _ = peers.insert(&id, device);
        }
    }

    /// The device a peer id belongs to, if recorded.
    pub fn peer_name(&self, peer: u64) -> Option<String> {
        match self.doc.get_map("peers").get(&peer.to_string())? {
            ValueOrContainer::Value(LoroValue::String(s)) => Some(s.to_string()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_follow_ids_for_entries() {
        assert_eq!(key_for("entries/parsing/x.hel"), "e:x");
        assert_eq!(key_for("x.hel"), "e:x");
        assert_eq!(key_for("entries/x.hel.age"), "p:entries/x.hel.age");
        assert_eq!(key_for("helia.toml"), "p:helia.toml");
    }

    #[test]
    fn text_names_invert() {
        for k in ["e:x", "p:a/b%c.txt"] {
            assert_eq!(key_of_text_name(&text_name(k)).as_deref(), Some(k));
        }
    }

    #[test]
    fn entries_round_trip() {
        for e in [
            Entry::Text { path: "a/b c.hel".into() },
            Entry::Blob { path: "assets/x y.pdf".into(), hash: "ab".into(), size: 7 },
        ] {
            assert_eq!(Entry::decode(&e.encode()), Some(e));
        }
    }
}
