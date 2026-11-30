//! `helia.kind(..)` declarations and metadata validation against schemas.

use std::collections::BTreeMap;
use std::sync::Arc;

use helia_core::{
    Content, Date, DateTime, FieldSpec, FieldType, Func, FuncRepr, KindSpec, Layouts, PdfSpec, RelationSpec, Span,
    Symbol, Term, Value, codes,
};

use crate::builtins::expect_str;
use crate::eval::{ArgList, R, Vm};
use crate::ops;

/// Fields every entry understands regardless of kind.
pub const BUILTIN_FIELDS: &[&str] = &["title", "author", "date", "tags", "visibility"];

fn parse_type(name: &str) -> Option<FieldType> {
    Some(match name {
        "string" | "str" => FieldType::String,
        "content" => FieldType::Content,
        "date" => FieldType::Date,
        "datetime" => FieldType::Datetime,
        "number" | "int" | "integer" | "float" => FieldType::Number,
        "boolean" | "bool" => FieldType::Boolean,
        "entry-ref" | "entry" => FieldType::EntryRef,
        "asset-ref" | "asset" => FieldType::AssetRef,
        "list" | "array" => FieldType::List(Box::new(FieldType::Any)),
        "any" => FieldType::Any,
        _ => return None,
    })
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.to_string()),
        Value::Content(c) => Some(c.plain_text()),
        _ => None,
    }
}

/// `helia.kind(name:, extends:, fields:, relations:, layout:, transcluded:,
/// skeletons:, pdf:)`.
pub fn declare(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let schema = |vm: &Vm, m: String| vm.error(codes::E_SCHEMA, span, m);
    let name = match al.named("name").or_else(|| al.eat()) {
        Some(Value::Str(s)) if !s.is_empty() => s,
        Some(other) => {
            return Err(schema(vm, format!("kind name must be a non-empty string, found {}", ops::repr_short(&other))));
        }
        None => return Err(vm.error(codes::E_ARITY, span, "missing argument: name")),
    };
    let extends = match al.named("extends") {
        Some(Value::None) => None,
        Some(Value::Str(s)) => Some(Symbol::new(&*s)),
        Some(Value::Func(f)) => match &f.repr {
            FuncRepr::Kind(k) => Some(k.name.clone()),
            _ => return Err(schema(vm, "extends must be a kind name or kind value".into())),
        },
        Some(other) => return Err(schema(vm, format!("extends must be a string, found {}", ops::long_name(&other)))),
        None if &*name == "note" => None,
        None => Some(Symbol::new("note")),
    };
    let mut fields = Vec::new();
    match al.named("fields") {
        None | Some(Value::None) => {}
        Some(Value::Dict(d)) => {
            for (fname, spec) in d.iter() {
                fields.push(field_spec(vm, fname, spec, span)?);
            }
        }
        Some(other) => {
            return Err(schema(vm, format!("fields must be a dictionary, found {}", ops::long_name(&other))));
        }
    }
    let mut relations = Vec::new();
    match al.named("relations") {
        None | Some(Value::None) => {}
        Some(Value::Dict(d)) => {
            for (rname, cols) in d.iter() {
                let Value::Array(cols) = cols else {
                    return Err(schema(vm, format!("relation `{rname}` must list field names")));
                };
                let mut fs = Vec::new();
                for c in cols.iter() {
                    fs.push(Symbol::new(&*expect_str(vm, c, span, "relation field")?));
                }
                relations.push(RelationSpec { name: Symbol::new(&**rname), fields: fs });
            }
        }
        Some(other) => {
            return Err(schema(vm, format!("relations must be a dictionary, found {}", ops::long_name(&other))));
        }
    }
    let func_or_none = |vm: &Vm, v: Option<Value>, what: &str| -> R<Option<Value>> {
        match v {
            None | Some(Value::None) => Ok(None),
            Some(f @ Value::Func(_)) => Ok(Some(f)),
            Some(other) => Err(vm.error(
                codes::E_SCHEMA,
                span,
                format!("{what} must be a function, found {}", ops::long_name(&other)),
            )),
        }
    };
    let page = func_or_none(vm, al.named("layout"), "layout")?;
    let transcluded = func_or_none(vm, al.named("transcluded"), "transcluded layout")?;
    let byline = func_or_none(vm, al.named("byline"), "byline")?;
    let mut pdf = PdfSpec::default();
    let mut pdf_layout = None;
    match al.named("pdf") {
        None | Some(Value::None) => {}
        Some(Value::Dict(d)) => {
            pdf.preamble = d.get("preamble").and_then(text_of);
            pdf.export = matches!(d.get("export"), Some(Value::Bool(true)));
            pdf_layout = func_or_none(vm, d.get("layout").cloned(), "pdf layout")?;
        }
        Some(other) => return Err(schema(vm, format!("pdf must be a dictionary, found {}", ops::long_name(&other)))),
    }
    let mut skeletons = BTreeMap::new();
    match al.named("skeletons") {
        None | Some(Value::None) => {}
        Some(Value::Dict(d)) => {
            for (k, v) in d.iter() {
                let Some(t) = text_of(v) else {
                    return Err(schema(vm, format!("skeleton `{k}` must be a string or raw block")));
                };
                skeletons.insert(Symbol::new(&**k), t);
            }
        }
        Some(other) => {
            return Err(schema(vm, format!("skeletons must be a dictionary, found {}", ops::long_name(&other))));
        }
    }
    al.finish(vm)?;
    let mut spec = KindSpec {
        name: Symbol::new(&*name),
        extends: extends.clone(),
        fields,
        relations,
        layouts: Layouts { page: page.unwrap_or(Value::None), transcluded, pdf: pdf_layout, byline },
        skeletons,
        pdf,
        defined_in: Some(vm.st.id.clone()),
    };
    if let Some(parent) = &extends {
        // A kind declared earlier in this entry (B-09) needs no host lookup
        // and no dependency on the kind index.
        let local = local_kind(vm, parent.as_str());
        if local.is_none() {
            vm.st.deps.kinds.insert(parent.clone());
        }
        match local.or_else(|| vm.host.kind(parent)) {
            Some(p) => spec.inherit(&p),
            None if parent.as_str() == "note" => {}
            None => return Err(vm.error(codes::E_UNKNOWN_KIND, span, format!("unknown kind `{parent}`"))),
        }
        vm.st.fact("kind-of", [Term::str(&*name), Term::str(parent.as_str())]);
    }
    for r in &spec.relations {
        for f in &r.fields {
            // `field.key` projects `key` from each element of a list field.
            let base = f.as_str().split_once('.').map_or(f.as_str(), |(b, _)| b);
            if spec.field(base).is_none() && !BUILTIN_FIELDS.contains(&base) {
                return Err(schema(vm, format!("relation `{}` projects unknown field `{f}`", r.name)));
            }
        }
    }
    Ok(Value::func(Func {
        name: Some(Symbol::new(&*name)),
        repr: FuncRepr::Kind(Arc::new(spec)),
        span: Some(vm.span(span)),
    }))
}

fn field_spec(vm: &Vm, fname: &str, spec: &Value, span: typst_syntax::Span) -> R<FieldSpec> {
    let schema = |m: String| vm.error(codes::E_SCHEMA, span, m);
    let mut fs = FieldSpec { name: Symbol::new(fname), ty: FieldType::Any, optional: false, default: None };
    match spec {
        Value::Str(t) => {
            fs.ty = parse_type(t).ok_or_else(|| schema(format!("unknown field type `{t}` for `{fname}`")))?;
        }
        Value::Dict(d) => {
            if let Some(e) = d.get("enum") {
                let Value::Array(vals) = e else {
                    return Err(schema(format!("enum of `{fname}` must be an array of strings")));
                };
                let mut v = Vec::new();
                for x in vals.iter() {
                    match x {
                        Value::Str(s) => v.push(s.to_string()),
                        _ => return Err(schema(format!("enum of `{fname}` must be an array of strings"))),
                    }
                }
                fs.ty = FieldType::Enum(v);
            } else if let Some(t) = d.get("type") {
                let Value::Str(t) = t else { return Err(schema(format!("type of `{fname}` must be a string"))) };
                fs.ty = parse_type(t).ok_or_else(|| schema(format!("unknown field type `{t}` for `{fname}`")))?;
            }
            if let Some(of) = d.get("of").or_else(|| d.get("list")) {
                let Value::Str(t) = of else {
                    return Err(schema(format!("element type of `{fname}` must be a string")));
                };
                let inner = parse_type(t).ok_or_else(|| schema(format!("unknown field type `{t}` for `{fname}`")))?;
                fs.ty = FieldType::List(Box::new(inner));
            }
            fs.optional = matches!(d.get("optional"), Some(Value::Bool(true)));
            fs.default = d.get("default").cloned();
            for k in d.keys() {
                if !matches!(&**k, "type" | "enum" | "default" | "optional" | "of" | "list") {
                    return Err(schema(format!("unknown option `{k}` in field `{fname}`")));
                }
            }
        }
        Value::None | Value::Auto => {}
        other => {
            return Err(schema(format!(
                "field `{fname}` must be a type name or a dictionary, found {}",
                ops::long_name(other)
            )));
        }
    }
    Ok(fs)
}

/// Coerce a metadata value to a field type. `Err` is the schema message.
pub fn coerce(ty: &FieldType, v: Value) -> Result<Value, String> {
    let bad = |v: &Value, what: &str| Err(format!("expected {what}, found {}", ops::repr_short(v)));
    match ty {
        FieldType::Any => Ok(v),
        FieldType::String => match v {
            Value::Str(_) => Ok(v),
            v => bad(&v, "a string"),
        },
        FieldType::Content => match v {
            Value::Content(_) => Ok(v),
            Value::Str(s) => Ok(Value::content(Content::text(&*s))),
            v => bad(&v, "content"),
        },
        FieldType::Date => match v {
            Value::Date(_) | Value::DateTime(_) => Ok(v),
            Value::Str(ref s) => match s.parse::<Date>() {
                Ok(d) => Ok(Value::Date(d)),
                Err(_) => match s.parse::<DateTime>() {
                    Ok(d) => Ok(Value::DateTime(d)),
                    Err(_) => bad(&v, "a date (YYYY-MM-DD)"),
                },
            },
            v => bad(&v, "a date"),
        },
        FieldType::Datetime => match v {
            Value::Date(_) | Value::DateTime(_) => Ok(v),
            Value::Str(ref s) => match s.parse::<DateTime>() {
                Ok(d) => Ok(Value::DateTime(d)),
                Err(_) => bad(&v, "a datetime (YYYY-MM-DDTHH:MM:SS)"),
            },
            v => bad(&v, "a datetime"),
        },
        FieldType::Number => match v {
            Value::Int(_) | Value::Float(_) => Ok(v),
            v => bad(&v, "a number"),
        },
        FieldType::Boolean => match v {
            Value::Bool(_) => Ok(v),
            v => bad(&v, "a boolean"),
        },
        FieldType::Enum(vals) => match &v {
            Value::Str(s) if vals.iter().any(|x| x == &**s) => Ok(v),
            _ => Err(format!(
                "expected one of {}, found {}",
                vals.iter().map(|s| ops::repr_str(s)).collect::<Vec<_>>().join(", "),
                ops::repr_short(&v)
            )),
        },
        FieldType::EntryRef => match v {
            Value::Str(_) => Ok(v),
            v => bad(&v, "an entry ID"),
        },
        FieldType::AssetRef => {
            if crate::value::is_asset(&v) {
                Ok(v)
            } else {
                bad(&v, "an asset (helia.asset(..))")
            }
        }
        FieldType::List(inner) => match v {
            Value::Array(a) => {
                let mut out = Vec::with_capacity(a.len());
                for x in a.iter() {
                    out.push(coerce(inner, x.clone())?);
                }
                Ok(Value::Array(out.into()))
            }
            Value::None => Ok(Value::array([])),
            single => Ok(Value::array([coerce(inner, single)?])),
        },
    }
}

/// Validate and complete metadata against the effective kind. Returns the
/// effective kind (if any).
pub fn finalize_meta(vm: &mut Vm) -> Option<Arc<KindSpec>> {
    let kind = match &vm.st.kind {
        Some((k, _)) => Some(k.clone()),
        None => match local_kind(vm, "note") {
            // The entry that defines `note` uses its own definition.
            Some(k) => Some(k),
            None => {
                let note = Symbol::new("note");
                vm.st.deps.kinds.insert(note.clone());
                vm.host.kind(&note)
            }
        },
    };
    let kind_span: Option<Span> = vm.st.kind.as_ref().and_then(|(_, s)| s.clone());
    let pid = vm.parsed.id.clone();
    let fallback = move || Span::new(pid.clone(), 0..0);
    // Builtin fields are always coerced leniently.
    for (k, ty) in [("title", FieldType::Content), ("date", FieldType::Date)] {
        if kind.as_ref().is_some_and(|kd| kd.field(k).is_some()) {
            continue;
        }
        if let Some((v, s)) = vm.st.meta.get(k).cloned()
            && let Ok(c) = coerce(&ty, v)
        {
            vm.st.meta.insert(Symbol::new(k), (c, s));
        }
    }
    let kind_ret = kind.clone();
    finalize_kind_fields(vm, kind.as_deref(), kind_span, &fallback);
    // Resolved visibility: explicit, else the kind default (above), else the
    // project default.
    if !vm.st.meta.contains_key("visibility")
        && let Some(v) = vm.host.setting("default-visibility")
    {
        vm.st.meta.insert(Symbol::new("visibility"), (v, None));
    }
    kind_ret
}

/// The defaults `finalize_meta` will fill in, computed without touching
/// `vm.st.meta`: kind field defaults for absent fields, then the project
/// default visibility. Lets `helia.self.meta` show the completed metadata
/// while the body is still being evaluated (B-08).
pub fn pending_defaults(vm: &mut Vm) -> Vec<(Symbol, Value)> {
    let kind = match &vm.st.kind {
        Some((k, _)) => Some(k.clone()),
        None => match local_kind(vm, "note") {
            Some(k) => Some(k),
            None => {
                let note = Symbol::new("note");
                vm.st.deps.kinds.insert(note.clone());
                vm.host.kind(&note)
            }
        },
    };
    let mut out: Vec<(Symbol, Value)> = Vec::new();
    if let Some(kind) = kind {
        for f in &kind.fields {
            if vm.st.meta.contains_key(f.name.as_str()) {
                continue;
            }
            if let Some(d) = &f.default {
                out.push((f.name.clone(), coerce(&f.ty, d.clone()).unwrap_or_else(|_| d.clone())));
            }
        }
    }
    if !vm.st.meta.contains_key("visibility")
        && !out.iter().any(|(k, _)| k.as_str() == "visibility")
        && let Some(v) = vm.host.setting("default-visibility")
    {
        out.push((Symbol::new("visibility"), v));
    }
    out
}

fn finalize_kind_fields(vm: &mut Vm, kind: Option<&KindSpec>, kind_span: Option<Span>, fallback: &dyn Fn() -> Span) {
    let Some(kind) = kind else { return };
    for f in &kind.fields {
        match vm.st.meta.get(f.name.as_str()).cloned() {
            Some((v, s)) => match coerce(&f.ty, v) {
                Ok(c) => {
                    vm.st.meta.insert(f.name.clone(), (c, s));
                }
                Err(m) => {
                    let span = s.clone().unwrap_or_else(fallback);
                    vm.diags.push(
                        helia_core::Diagnostic::error(
                            codes::E_SCHEMA,
                            format!("field `{}` of kind `{}`: {m}", f.name, kind.name),
                        )
                        .with_span(span),
                    );
                }
            },
            None => match &f.default {
                Some(d) => {
                    let d = coerce(&f.ty, d.clone()).unwrap_or_else(|_| d.clone());
                    vm.st.meta.insert(f.name.clone(), (d, None));
                }
                None if !f.optional => {
                    let span = kind_span
                        .clone()
                        .or_else(|| vm.st.meta.values().find_map(|(_, s)| s.clone()))
                        .unwrap_or_else(fallback);
                    vm.diags.push(
                        helia_core::Diagnostic::error(
                            codes::E_SCHEMA,
                            format!("missing required field `{}` of kind `{}`", f.name, kind.name),
                        )
                        .with_span(span),
                    );
                }
                None => {}
            },
        }
    }
    if vm.st.strict {
        let unknown: Vec<(Symbol, Option<Span>)> = vm
            .st
            .meta
            .iter()
            .filter(|(k, _)| kind.field(k.as_str()).is_none() && !BUILTIN_FIELDS.contains(&k.as_str()))
            .map(|(k, (_, s))| (k.clone(), s.clone()))
            .collect();
        for (k, s) in unknown {
            vm.diags.push(
                helia_core::Diagnostic::warning(
                    codes::W_UNKNOWN_FIELD,
                    format!("field `{k}` is not declared by kind `{}`", kind.name),
                )
                .with_span(s.unwrap_or_else(fallback)),
            );
        }
    }
    let _ = ();
}

/// A kind with this name defined at the top level of the current entry.
fn local_kind(vm: &Vm, name: &str) -> Option<Arc<KindSpec>> {
    let root = vm.scopes.frames.first()?;
    root.vars.iter().rev().find_map(|(_, slot)| match slot {
        crate::eval::Slot::Val(Value::Func(f)) => match &f.repr {
            FuncRepr::Kind(k) if k.name.as_str() == name && k.defined_in.as_ref() == Some(&vm.st.id) => Some(k.clone()),
            _ => None,
        },
        _ => None,
    })
}
