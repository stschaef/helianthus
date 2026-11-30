//! Declarations that cross crate boundaries: externs, captures, assets,
//! kinds, queries.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};

use crate::facts::Shape;
use crate::hash::{Hash, StableHash};
use crate::ids::Symbol;
use crate::value::Value;

// ---------------------------------------------------------------- externs

/// Declared type of an extern argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArgType {
    String,
    Content,
    Int,
    Float,
    Number,
    Bool,
    Json,
    Capture,
    Asset,
    Any,
}

impl ArgType {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "string" | "str" => ArgType::String,
            "content" => ArgType::Content,
            "int" => ArgType::Int,
            "float" => ArgType::Float,
            "number" => ArgType::Number,
            "bool" | "boolean" => ArgType::Bool,
            "json" => ArgType::Json,
            "capture" => ArgType::Capture,
            "asset" => ArgType::Asset,
            "any" => ArgType::Any,
            _ => return None,
        })
    }
}

/// What an extern returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReturnType {
    Svg,
    Html,
    Text,
    Json,
    Png,
    Asset,
}

impl ReturnType {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "svg" => ReturnType::Svg,
            "html" => ReturnType::Html,
            "text" => ReturnType::Text,
            "json" => ReturnType::Json,
            "png" => ReturnType::Png,
            "asset" => ReturnType::Asset,
            _ => return None,
        })
    }
    /// `json` and `text` results are language data, awaited during
    /// elaboration. The rest are placeholders resolved in the effects stage.
    pub fn is_data(self) -> bool {
        matches!(self, ReturnType::Json | ReturnType::Text)
    }
}

/// How an extern runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RunSpec {
    /// A subprocess. `stdin` is computed by the evaluator (the declaration's
    /// `stdin` closure applied to the arguments) and carried in the request.
    Command {
        /// argv; `argv[0]` resolved on PATH or under the project's `bin/`.
        command: Vec<String>,
        /// How to interpret stdout: `"svg"`, `"html"`, `"text"`, `"json"`,
        /// `"png"`, or `"asset:<ext>"`.
        stdout: String,
        timeout_secs: u64,
        network: bool,
        /// Extra read-only paths the extern may access.
        read_paths: Vec<Utf8PathBuf>,
        /// Files to materialize in the scratch dir: name -> argument name
        /// whose (string) value is written there.
        files: BTreeMap<String, Symbol>,
    },
    /// An in-process renderer: `"typst-math"`, `"typst"`, `"hayagriva"`.
    InProcess(Symbol),
}

/// A declared extern (the value of `helia.extern(..)`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExternSpec {
    pub name: Symbol,
    pub args: Vec<(Symbol, ArgType)>,
    pub returns: ReturnType,
    pub run: RunSpec,
    pub version: String,
    /// Skip sanitization of svg/html output.
    pub trusted: bool,
    /// Max concurrent runs of this extern (None: global default).
    pub concurrency: Option<usize>,
}

impl ExternSpec {
    /// The built-in in-process typst math extern used by `$..$`.
    pub fn typst_math() -> Arc<ExternSpec> {
        Arc::new(ExternSpec {
            name: "typst-math".into(),
            args: vec![("src".into(), ArgType::String), ("block".into(), ArgType::Bool)],
            returns: ReturnType::Svg,
            run: RunSpec::InProcess("typst-math".into()),
            version: "typst-math-1".into(),
            trusted: true,
            concurrency: None,
        })
    }
    /// The built-in in-process typst fragment extern.
    pub fn typst_fragment() -> Arc<ExternSpec> {
        Arc::new(ExternSpec {
            name: "typst".into(),
            args: vec![("src".into(), ArgType::String)],
            returns: ReturnType::Svg,
            run: RunSpec::InProcess("typst".into()),
            version: "typst-1".into(),
            trusted: true,
            concurrency: None,
        })
    }
}

/// One call of an extern: the unit of caching.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExternRequest {
    pub spec: Arc<ExternSpec>,
    /// Arguments by declared name, in declaration order.
    pub args: Vec<(Symbol, Value)>,
    /// Precomputed stdin for `RunSpec::Command`.
    pub stdin: Option<Arc<str>>,
    /// `blake3(spec, args, stdin)`. The runner additionally mixes in the
    /// resolved command path when forming the store key.
    pub key: Hash,
}

impl ExternRequest {
    pub fn new(spec: Arc<ExternSpec>, args: Vec<(Symbol, Value)>, stdin: Option<Arc<str>>) -> Self {
        let key = (&*spec, &args, &stdin).stable_hash();
        Self { spec, args, stdin, key }
    }

    /// Request for typst math `$src$` (inline) or `$ src $` (block).
    pub fn typst_math(src: &str, block: bool) -> Self {
        Self::new(
            ExternSpec::typst_math(),
            vec![("src".into(), Value::str(src)), ("block".into(), Value::Bool(block))],
            None,
        )
    }

    /// `$..$` math for an HTML page as MathML: the `typst-math` extern with
    /// `mathml: true`, whose result is an HTML `<math>` element, or the SVG
    /// of [`ExternRequest::typst_math`] for formulas MathML cannot express.
    pub fn typst_math_mathml(src: &str, block: bool) -> Self {
        Self::new(
            ExternSpec::typst_math(),
            vec![
                ("src".into(), Value::str(src)),
                ("block".into(), Value::Bool(block)),
                ("mathml".into(), Value::Bool(true)),
            ],
            None,
        )
    }

    pub fn arg(&self, name: &str) -> Option<&Value> {
        self.args.iter().find(|(k, _)| k.as_str() == name).map(|(_, v)| v)
    }
}

/// The result of an extern call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ExternResult {
    Svg(Arc<str>),
    Html(Arc<str>),
    Text(Arc<str>),
    Json(Value),
    Png(#[serde(with = "bytes_b64")] Arc<[u8]>),
    Asset(AssetRecord),
}

mod bytes_b64 {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serializer};

    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn serialize<S: Serializer>(b: &Arc<[u8]>, s: S) -> Result<S::Ok, S::Error> {
        let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
        for c in b.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for i in 0..4 {
                if i <= c.len() {
                    out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        s.serialize_str(&out)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<[u8]>, D::Error> {
        let s = String::deserialize(d)?;
        let mut out = Vec::with_capacity(s.len() / 4 * 3);
        let mut buf = 0u32;
        let mut bits = 0;
        for ch in s.bytes().filter(|&c| c != b'=') {
            let v = T.iter().position(|&t| t == ch).ok_or_else(|| serde::de::Error::custom("bad base64"))? as u32;
            buf = buf << 6 | v;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
            }
        }
        Ok(out.into())
    }
}

// ---------------------------------------------------------------- assets

/// A resolved asset.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AssetRecord {
    /// The name it was requested by (path relative to an assets root).
    pub name: String,
    pub hash: Hash,
    pub mime: String,
    pub size: u64,
    /// Output URL, e.g. `/assets/<hash>.png`.
    pub url: String,
}

impl AssetRecord {
    /// File extension used in the output (`assets/<hash>.<ext>`).
    pub fn ext(&self) -> &str {
        self.name.rsplit_once('.').map(|(_, e)| e).unwrap_or("bin")
    }
}

// ---------------------------------------------------------------- captures

/// The `source` argument of `helia.capture`, as written (`~` unexpanded).
/// `helia-capture` classifies it as path / git / jj / remote.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CaptureSource(pub String);

impl CaptureSource {
    pub fn is_remote(&self) -> bool {
        let s = &self.0;
        s.starts_with("https://")
            || s.starts_with("http://")
            || s.starts_with("git@")
            || s.starts_with("file://")
            || s.starts_with("ssh://")
    }
}

/// Which part of a captured file to take.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Selector {
    /// 1-based inclusive line range.
    pub lines: Option<(u32, u32)>,
    /// Text between the first match of the first regex and the next match of
    /// the second (exclusive of the marker lines).
    pub between: Option<(String, String)>,
    /// Symbol name (v2, tree-sitter).
    pub symbol: Option<String>,
}

impl Selector {
    pub fn is_empty(&self) -> bool {
        self.lines.is_none() && self.between.is_none() && self.symbol.is_none()
    }
}

/// A capture request from `helia.capture`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CaptureRequest {
    pub source: CaptureSource,
    pub path: Utf8PathBuf,
    /// Commit, jj change ID, or (remote only) branch name.
    pub rev: Option<String>,
    pub selector: Selector,
    /// `lang: auto` is `None`.
    pub lang: Option<String>,
}

/// A resolved capture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptureRecord {
    pub source: CaptureSource,
    pub path: Utf8PathBuf,
    pub rev: Option<String>,
    /// Resolved commit for git/jj/remote sources.
    pub commit: Option<String>,
    /// The selected text.
    pub text: Arc<str>,
    /// BLAKE3 of the full file snapshot in the store.
    pub hash: Hash,
    /// Some(true) when the working copy differs from the stored snapshot.
    pub stale: Option<bool>,
    pub url: Option<String>,
    pub lang: Option<String>,
    /// First line number of `text` in the file (1-based).
    pub start_line: u32,
}

// ---------------------------------------------------------------- kinds

/// A metadata field type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FieldType {
    String,
    Content,
    Date,
    Datetime,
    Number,
    Boolean,
    Enum(Vec<String>),
    EntryRef,
    AssetRef,
    List(Box<FieldType>),
    Any,
}

/// One schema field of a kind.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldSpec {
    pub name: Symbol,
    pub ty: FieldType,
    pub optional: bool,
    pub default: Option<Value>,
}

/// A kind-declared relation: `name(entry, field1, field2, ..)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RelationSpec {
    pub name: Symbol,
    pub fields: Vec<Symbol>,
}

/// Layout functions of a kind. Each is a `Value::Func` taking
/// `(entry, body)` and returning content. `Value::None` means "identity".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layouts {
    pub page: Value,
    pub transcluded: Option<Value>,
    pub pdf: Option<Value>,
    /// `byline: entry => content`: the line shown after the entry's title
    /// where it is transcluded (venue and year, ...). Takes the entry record
    /// only; evaluated in the first pass and kept as the `byline` fact.
    #[serde(default)]
    pub byline: Option<Value>,
}

/// PDF export options of a kind.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct PdfSpec {
    pub preamble: Option<String>,
    pub export: bool,
}

/// A kind: schema, relations, layouts, skeletons.
///
/// A `KindSpec` held by a value is already *resolved*: inherited fields,
/// relations, layouts and skeletons from `extends` have been merged in (see
/// [`KindSpec::inherit`]). `extends` is kept for the `kind-of` fact.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KindSpec {
    pub name: Symbol,
    pub extends: Option<Symbol>,
    pub fields: Vec<FieldSpec>,
    pub relations: Vec<RelationSpec>,
    pub layouts: Layouts,
    pub skeletons: BTreeMap<Symbol, String>,
    pub pdf: PdfSpec,
    /// Entry that declared the kind.
    pub defined_in: Option<crate::ids::EntryId>,
}

impl KindSpec {
    /// Merge a parent into this kind: parent fields/relations not overridden
    /// by name are prepended; missing layouts and skeletons are inherited;
    /// pdf preamble inherited when unset.
    pub fn inherit(&mut self, parent: &KindSpec) {
        let mine: BTreeSet<_> = self.fields.iter().map(|f| f.name.clone()).collect();
        let mut fields: Vec<_> = parent.fields.iter().filter(|f| !mine.contains(&f.name)).cloned().collect();
        fields.append(&mut self.fields);
        self.fields = fields;

        let mine: BTreeSet<_> = self.relations.iter().map(|r| r.name.clone()).collect();
        let mut rels: Vec<_> = parent.relations.iter().filter(|r| !mine.contains(&r.name)).cloned().collect();
        rels.append(&mut self.relations);
        self.relations = rels;

        if self.layouts.page == Value::None {
            self.layouts.page = parent.layouts.page.clone();
        }
        if self.layouts.transcluded.is_none() {
            self.layouts.transcluded = parent.layouts.transcluded.clone();
        }
        if self.layouts.pdf.is_none() {
            self.layouts.pdf = parent.layouts.pdf.clone();
        }
        if self.layouts.byline.is_none() {
            self.layouts.byline = parent.layouts.byline.clone();
        }
        for (k, v) in &parent.skeletons {
            self.skeletons.entry(k.clone()).or_insert_with(|| v.clone());
        }
        if self.pdf.preamble.is_none() {
            self.pdf.preamble = parent.pdf.preamble.clone();
        }
    }

    pub fn field(&self, name: &str) -> Option<&FieldSpec> {
        self.fields.iter().find(|f| f.name.as_str() == name)
    }
}

// ---------------------------------------------------------------- queries

/// A query made by an entry during elaboration (for memo keys).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueryRequest {
    pub program: Arc<str>,
    pub shape: Option<Shape>,
    /// Relations the program reads (transitively through rules).
    pub reads: BTreeSet<Symbol>,
    pub uses_today: bool,
}
