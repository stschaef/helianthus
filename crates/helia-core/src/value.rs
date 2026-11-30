//! Runtime values of the language.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use indexmap::IndexMap;
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::content::Content;
use crate::date::{Date, DateTime};
use crate::hash::{Hash, StableHash};
use crate::ids::{EntryId, Label, Span, Symbol};
use crate::spec::{ExternSpec, KindSpec};

/// A typst dictionary: string keys in insertion order.
pub type Dict = IndexMap<Arc<str>, Value>;

/// A host-produced record (entry record, capture record, asset record,
/// metadata). Fields are sorted by name so hashing is order-independent.
pub type Record = BTreeMap<Symbol, Value>;

/// The name of a runtime type, as returned by typst's `type()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TypeTag {
    None,
    Auto,
    Bool,
    Int,
    Float,
    Str,
    Date,
    Datetime,
    Array,
    Dictionary,
    Function,
    Content,
    Type,
    Record,
    Label,
    Module,
}

impl TypeTag {
    /// typst's printed name (`repr(type(x))`).
    pub fn name(self) -> &'static str {
        match self {
            TypeTag::None => "none",
            TypeTag::Auto => "auto",
            TypeTag::Bool => "bool",
            TypeTag::Int => "int",
            TypeTag::Float => "float",
            TypeTag::Str => "str",
            TypeTag::Date | TypeTag::Datetime => "datetime",
            TypeTag::Array => "array",
            TypeTag::Dictionary => "dictionary",
            TypeTag::Function => "function",
            TypeTag::Content => "content",
            TypeTag::Type => "type",
            TypeTag::Record => "dictionary",
            TypeTag::Label => "label",
            TypeTag::Module => "module",
        }
    }
}

/// A runtime value.
#[derive(Clone)]
pub enum Value {
    None,
    Auto,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Arc<str>),
    Date(Date),
    DateTime(DateTime),
    Array(Arc<[Value]>),
    Dict(Arc<Dict>),
    Func(Arc<Func>),
    Content(Arc<Content>),
    Type(TypeTag),
    /// A host record; behaves like a read-only dictionary with field access.
    Record(Arc<Record>),
    /// A typst label value `<name>`.
    Label(Label),
    /// A module-like namespace (`calc`, `project`, `helia.date`, an imported
    /// entry bound by `#import "id"` without a list).
    Module(Arc<ModuleValue>),
}

/// A namespace value.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModuleValue {
    pub name: Symbol,
    pub members: BTreeMap<Symbol, Value>,
}

/// Positional and named call arguments (after spreading).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Args {
    pub pos: Vec<Value>,
    pub named: IndexMap<Symbol, Value>,
}

/// A function value.
#[derive(Clone, Debug, Serialize)]
pub struct Func {
    /// The name it was defined under, if any (for `repr` and diagnostics).
    pub name: Option<Symbol>,
    pub repr: FuncRepr,
    /// Where it was defined.
    pub span: Option<Span>,
}

/// What a function actually is.
#[derive(Clone, Debug, Serialize)]
pub enum FuncRepr {
    /// A user closure.
    Closure(Closure),
    /// A built-in, identified by its fully qualified name: `"str"`,
    /// `"calc.abs"`, `"helia.meta"`, `"heading"`, ...
    Builtin(Symbol),
    /// A method bound to its receiver, e.g. `"array.map"` on an array, or
    /// `"capture.code"` on a capture record.
    Bound { method: Symbol, receiver: Value },
    /// `f.with(..args)`.
    With { func: Arc<Func>, args: Args },
    /// A kind value returned by `helia.kind`. Calling it applies the kind to
    /// content (`#show: todo`).
    Kind(Arc<KindSpec>),
    /// An extern value returned by `helia.extern`. Calling it produces an
    /// island (or data, for `json`/`text` returns).
    Extern(Arc<ExternSpec>),
}

/// A user closure. Evaluated by `helia-elab`; opaque to everyone else.
#[derive(Clone)]
pub struct Closure {
    /// Entry the closure was defined in.
    pub entry: EntryId,
    /// The `Closure` syntax node (params and body).
    pub node: typst_syntax::SyntaxNode,
    /// Hash of the defining entry's source text.
    pub source_hash: Hash,
    /// Captured free variables.
    pub env: Arc<BTreeMap<Symbol, Value>>,
    /// Name bound for recursion (the `let` name), if any.
    pub name: Option<Symbol>,
}

impl fmt::Debug for Closure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Closure")
            .field("entry", &self.entry)
            .field("name", &self.name)
            .field("text", &self.node.full_text().as_str())
            .finish_non_exhaustive()
    }
}

impl Serialize for Closure {
    /// Closures serialize by identity: entry, source text of the node, and the
    /// captured environment. Two closures with equal serializations behave
    /// identically, which is what early cutoff needs.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(Some(4))?;
        m.serialize_entry("entry", &self.entry)?;
        m.serialize_entry("name", &self.name)?;
        m.serialize_entry("text", self.node.full_text().as_str())?;
        m.serialize_entry("env", &*self.env)?;
        m.end()
    }
}

impl Func {
    pub fn builtin(name: impl Into<Symbol>) -> Self {
        Func { name: None, repr: FuncRepr::Builtin(name.into()), span: None }
    }
    pub fn bound(method: impl Into<Symbol>, receiver: Value) -> Self {
        Func { name: None, repr: FuncRepr::Bound { method: method.into(), receiver }, span: None }
    }
    pub fn display_name(&self) -> String {
        if let Some(n) = &self.name {
            return n.to_string();
        }
        match &self.repr {
            FuncRepr::Builtin(n) => n.to_string(),
            FuncRepr::Bound { method, .. } => method.to_string(),
            FuncRepr::Kind(k) => k.name.to_string(),
            FuncRepr::Extern(e) => e.name.to_string(),
            FuncRepr::With { func, .. } => func.display_name(),
            FuncRepr::Closure(_) => "(..) => ..".into(),
        }
    }
}

impl Value {
    pub fn str(s: impl AsRef<str>) -> Self {
        Value::Str(Arc::from(s.as_ref()))
    }
    pub fn array(v: impl IntoIterator<Item = Value>) -> Self {
        Value::Array(v.into_iter().collect())
    }
    pub fn dict(v: impl IntoIterator<Item = (Arc<str>, Value)>) -> Self {
        Value::Dict(Arc::new(v.into_iter().collect()))
    }
    pub fn record(v: impl IntoIterator<Item = (Symbol, Value)>) -> Self {
        Value::Record(Arc::new(v.into_iter().collect()))
    }
    pub fn content(c: Content) -> Self {
        Value::Content(Arc::new(c))
    }
    pub fn func(f: Func) -> Self {
        Value::Func(Arc::new(f))
    }

    pub fn type_tag(&self) -> TypeTag {
        match self {
            Value::None => TypeTag::None,
            Value::Auto => TypeTag::Auto,
            Value::Bool(_) => TypeTag::Bool,
            Value::Int(_) => TypeTag::Int,
            Value::Float(_) => TypeTag::Float,
            Value::Str(_) => TypeTag::Str,
            Value::Date(_) => TypeTag::Date,
            Value::DateTime(_) => TypeTag::Datetime,
            Value::Array(_) => TypeTag::Array,
            Value::Dict(_) => TypeTag::Dictionary,
            Value::Func(_) => TypeTag::Function,
            Value::Content(_) => TypeTag::Content,
            Value::Type(_) => TypeTag::Type,
            Value::Record(_) => TypeTag::Record,
            Value::Label(_) => TypeTag::Label,
            Value::Module(_) => TypeTag::Module,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Field lookup on dictionaries, records and modules.
    pub fn field(&self, name: &str) -> Option<Value> {
        match self {
            Value::Dict(d) => d.get(name).cloned(),
            Value::Record(r) => r.get(name).cloned(),
            Value::Module(m) => m.members.get(name).cloned(),
            _ => None,
        }
    }

    /// Truthiness is not a typst concept; this is only `Bool(true)`.
    pub fn is_true(&self) -> bool {
        matches!(self, Value::Bool(true))
    }

    /// Convert to JSON. Functions become `{"$func": name, "hash": ..}`,
    /// content becomes `{"$content": plain text}`.
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::Value as J;
        match self {
            Value::None | Value::Auto => J::Null,
            Value::Bool(b) => J::Bool(*b),
            Value::Int(i) => J::from(*i),
            Value::Float(f) => serde_json::Number::from_f64(*f).map(J::Number).unwrap_or(J::Null),
            Value::Str(s) => J::String(s.to_string()),
            Value::Date(d) => J::String(d.to_string()),
            Value::DateTime(d) => J::String(d.to_string()),
            Value::Array(a) => J::Array(a.iter().map(Value::to_json).collect()),
            Value::Dict(d) => J::Object(d.iter().map(|(k, v)| (k.to_string(), v.to_json())).collect()),
            Value::Record(r) => J::Object(r.iter().map(|(k, v)| (k.to_string(), v.to_json())).collect()),
            Value::Module(m) => J::Object(m.members.iter().map(|(k, v)| (k.to_string(), v.to_json())).collect()),
            Value::Content(c) => J::String(c.plain_text()),
            Value::Type(t) => J::String(t.name().to_string()),
            Value::Label(l) => J::String(format!("<{l}>")),
            Value::Func(f) => serde_json::json!({"$func": f.display_name(), "hash": f.stable_hash().to_hex()}),
        }
    }

    /// Convert from JSON (objects become dictionaries, numbers become int if
    /// integral else float).
    pub fn from_json(j: &serde_json::Value) -> Value {
        use serde_json::Value as J;
        match j {
            J::Null => Value::None,
            J::Bool(b) => Value::Bool(*b),
            J::Number(n) => match n.as_i64() {
                Some(i) => Value::Int(i),
                None => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
            },
            J::String(s) => Value::str(s),
            J::Array(a) => Value::array(a.iter().map(Value::from_json)),
            J::Object(o) => Value::dict(o.iter().map(|(k, v)| (Arc::from(k.as_str()), Value::from_json(v)))),
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::None => f.write_str("none"),
            Value::Auto => f.write_str("auto"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Float(x) => write!(f, "{x:?}"),
            Value::Str(s) => write!(f, "{s:?}"),
            Value::Date(d) => write!(f, "{d}"),
            Value::DateTime(d) => write!(f, "{d}"),
            Value::Array(a) => f.debug_list().entries(a.iter()).finish(),
            Value::Dict(d) => f.debug_map().entries(d.iter()).finish(),
            Value::Record(r) => f.debug_map().entries(r.iter()).finish(),
            Value::Func(func) => write!(f, "<func {}>", func.display_name()),
            Value::Content(c) => write!(f, "[{}]", c.plain_text()),
            Value::Type(t) => f.write_str(t.name()),
            Value::Label(l) => write!(f, "<{l}>"),
            Value::Module(m) => write!(f, "<module {}>", m.name),
        }
    }
}

impl PartialEq for Value {
    /// Structural equality. Floats compare by bits so equality is reflexive;
    /// functions compare by stable hash. (typst `==` semantics, such as
    /// `1 == 1.0`, are implemented by the evaluator, not here.)
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::None, Value::None) | (Value::Auto, Value::Auto) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a.to_bits() == b.to_bits(),
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Date(a), Value::Date(b)) => a == b,
            (Value::DateTime(a), Value::DateTime(b)) => a == b,
            (Value::Array(a), Value::Array(b)) => a == b,
            (Value::Dict(a), Value::Dict(b)) => a == b,
            (Value::Record(a), Value::Record(b)) => a == b,
            (Value::Content(a), Value::Content(b)) => a == b,
            (Value::Type(a), Value::Type(b)) => a == b,
            (Value::Label(a), Value::Label(b)) => a == b,
            (Value::Module(a), Value::Module(b)) => a == b,
            (Value::Func(a), Value::Func(b)) => Arc::ptr_eq(a, b) || a.stable_hash() == b.stable_hash(),
            _ => false,
        }
    }
}

impl Serialize for Value {
    /// Canonical, tagged encoding used for hashing and for the JSON sidecars.
    /// Scalars are externally tagged so `1` and `1.0` and `"1"` differ.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        fn tagged<S: Serializer, T: Serialize + ?Sized>(s: S, tag: &str, v: &T) -> Result<S::Ok, S::Error> {
            let mut m = s.serialize_map(Some(1))?;
            m.serialize_entry(tag, v)?;
            m.end()
        }
        match self {
            Value::None => s.serialize_unit_variant("Value", 0, "none"),
            Value::Auto => s.serialize_unit_variant("Value", 1, "auto"),
            Value::Bool(b) => tagged(s, "bool", b),
            Value::Int(i) => tagged(s, "int", i),
            Value::Float(f) => tagged(s, "float", &f.to_bits()),
            Value::Str(x) => tagged(s, "str", &**x),
            Value::Date(d) => tagged(s, "date", d),
            Value::DateTime(d) => tagged(s, "datetime", d),
            Value::Array(a) => {
                struct Seq<'a>(&'a [Value]);
                impl Serialize for Seq<'_> {
                    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                        let mut q = s.serialize_seq(Some(self.0.len()))?;
                        for v in self.0 {
                            q.serialize_element(v)?;
                        }
                        q.end()
                    }
                }
                tagged(s, "array", &Seq(a))
            }
            Value::Dict(d) => tagged(s, "dict", &**d),
            Value::Record(r) => tagged(s, "record", &**r),
            Value::Func(f) => tagged(s, "func", &**f),
            Value::Content(c) => tagged(s, "content", &**c),
            Value::Type(t) => tagged(s, "type", t),
            Value::Label(l) => tagged(s, "label", l),
            Value::Module(m) => tagged(s, "module", &**m),
        }
    }
}

impl<'de> Deserialize<'de> for Value {
    /// Inverse of `Serialize` for every variant except functions and modules,
    /// which deserialize to `none` (they cannot cross a process boundary).
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let j = serde_json::Value::deserialize(d)?;
        value_from_tagged(&j).map_err(D::Error::custom)
    }
}

fn value_from_tagged(j: &serde_json::Value) -> Result<Value, String> {
    use serde_json::Value as J;
    match j {
        J::String(s) if s == "none" => return Ok(Value::None),
        J::String(s) if s == "auto" => return Ok(Value::Auto),
        _ => {}
    }
    let J::Object(o) = j else { return Err(format!("bad value encoding: {j}")) };
    let Some((tag, v)) = o.iter().next() else { return Err("empty value".into()) };
    let de = |e: serde_json::Error| e.to_string();
    Ok(match tag.as_str() {
        "bool" => Value::Bool(serde_json::from_value(v.clone()).map_err(de)?),
        "int" => Value::Int(serde_json::from_value(v.clone()).map_err(de)?),
        "float" => Value::Float(f64::from_bits(serde_json::from_value(v.clone()).map_err(de)?)),
        "str" => Value::Str(serde_json::from_value::<String>(v.clone()).map_err(de)?.into()),
        "date" => Value::Date(serde_json::from_value(v.clone()).map_err(de)?),
        "datetime" => Value::DateTime(serde_json::from_value(v.clone()).map_err(de)?),
        "array" => {
            let J::Array(a) = v else { return Err("array".into()) };
            Value::Array(a.iter().map(value_from_tagged).collect::<Result<_, _>>()?)
        }
        "dict" => {
            let J::Object(m) = v else { return Err("dict".into()) };
            let mut d = Dict::new();
            for (k, v) in m {
                d.insert(Arc::from(k.as_str()), value_from_tagged(v)?);
            }
            Value::Dict(Arc::new(d))
        }
        "record" => {
            let J::Object(m) = v else { return Err("record".into()) };
            let mut r = Record::new();
            for (k, v) in m {
                r.insert(Symbol::new(k), value_from_tagged(v)?);
            }
            Value::Record(Arc::new(r))
        }
        "content" => Value::Content(Arc::new(serde_json::from_value(v.clone()).map_err(de)?)),
        "type" => Value::Type(serde_json::from_value(v.clone()).map_err(de)?),
        "label" => Value::Label(serde_json::from_value(v.clone()).map_err(de)?),
        "func" | "module" => Value::None,
        t => return Err(format!("unknown value tag {t}")),
    })
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}
impl From<i64> for Value {
    fn from(i: i64) -> Self {
        Value::Int(i)
    }
}
impl From<f64> for Value {
    fn from(f: f64) -> Self {
        Value::Float(f)
    }
}
impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::str(s)
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s.into())
    }
}
impl From<Content> for Value {
    fn from(c: Content) -> Self {
        Value::content(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serde_roundtrip() {
        let v = Value::dict([
            ("a".into(), Value::Int(1)),
            ("b".into(), Value::Float(1.0)),
            ("c".into(), Value::array([Value::None, Value::str("x"), Value::Date(Date::new(2026, 1, 2).unwrap())])),
        ]);
        let s = serde_json::to_string(&v).unwrap();
        let back: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v, back);
        assert_ne!(Value::Int(1).stable_hash(), Value::Float(1.0).stable_hash());
    }
}
