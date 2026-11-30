//! Stable content hashing.
//!
//! Every value that crosses the incremental build graph has a stable BLAKE3
//! hash so salsa-style early cutoff can compare outputs. The canonical
//! encoding is the value's JSON serialization (see `value.rs` for how
//! functions serialize), which is deterministic because every map in the
//! shared types is ordered.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A BLAKE3 hash with serde support (hex string) and a total order.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hash(pub blake3::Hash);

impl Hash {
    pub fn of(bytes: &[u8]) -> Self {
        // Large inputs (such as `facts.json`) are hashed on all cores.
        #[cfg(not(target_arch = "wasm32"))]
        if bytes.len() >= 1 << 20 {
            let mut h = blake3::Hasher::new();
            h.update_rayon(bytes);
            return Self(h.finalize());
        }
        Self(blake3::hash(bytes))
    }
    pub fn to_hex(&self) -> String {
        self.0.to_hex().to_string()
    }
    pub fn from_hex(s: &str) -> Option<Self> {
        blake3::Hash::from_hex(s).ok().map(Self)
    }
    pub fn as_bytes(&self) -> &[u8; 32] {
        self.0.as_bytes()
    }
    /// Hash a sequence of parts with length prefixes (unambiguous).
    pub fn of_parts<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> Self {
        let mut h = blake3::Hasher::new();
        for p in parts {
            h.update(&(p.len() as u64).to_le_bytes());
            h.update(p);
        }
        Self(h.finalize())
    }
}

impl PartialOrd for Hash {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Hash {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.as_bytes().cmp(other.0.as_bytes())
    }
}

impl fmt::Debug for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", &self.to_hex()[..12])
    }
}
impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl Serialize for Hash {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}
impl<'de> Deserialize<'de> for Hash {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Hash::from_hex(&s).ok_or_else(|| serde::de::Error::custom("bad hash"))
    }
}

/// Stable content hash, derived from the canonical JSON encoding.
/// Hash a value through its `std::hash::Hash` impl into BLAKE3. Much faster
/// than [`StableHash`] (no JSON), but only stable within one build of the
/// program: for in-memory early cutoff, never for anything persisted.
pub fn hash_in_memory<T: std::hash::Hash + ?Sized>(v: &T) -> Hash {
    struct W(blake3::Hasher);
    impl std::hash::Hasher for W {
        fn write(&mut self, bytes: &[u8]) {
            self.0.update(bytes);
        }
        fn finish(&self) -> u64 {
            unreachable!("only the BLAKE3 digest is read")
        }
    }
    let mut w = W(blake3::Hasher::new());
    v.hash(&mut w);
    Hash(w.0.finalize())
}

pub trait StableHash {
    fn stable_hash(&self) -> Hash;
}

impl<T: Serialize + ?Sized> StableHash for T {
    fn stable_hash(&self) -> Hash {
        // The JSON is streamed into the hasher (same bytes, same hash as
        // hashing `serde_json::to_vec`), without materialising it.
        let mut h = blake3::Hasher::new();
        serde_json::to_writer(&mut h, self).expect("shared types always serialize");
        Hash(h.finalize())
    }
}
