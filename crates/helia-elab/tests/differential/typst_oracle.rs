//! The reference side of the differential test: evaluate a pure code-mode
//! program with the real typst 0.15 evaluator in a scratch world and return
//! the `repr()` of the result.

use comemo::Track;
use typst::diag::{FileError, FileResult};
use typst::engine::Sink;
use typst::foundations::{Bytes, Context, Datetime, Duration, Repr, Scope};
use typst::introspection::EmptyIntrospector;
use typst::routines::SpanMode;
use typst::syntax::{FileId, RootedPath, Source, Span, SyntaxMode, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};

/// A world with the default library, no fonts, no files, and no clock.
pub struct ScratchWorld {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    main: FileId,
    source: Source,
}

impl ScratchWorld {
    pub fn new() -> Self {
        let path = VirtualPath::new("main.typ").expect("valid virtual path");
        let main = RootedPath::new(VirtualRoot::Project, path).intern();
        ScratchWorld {
            library: LazyHash::new(Library::default()),
            book: LazyHash::new(FontBook::new()),
            main,
            source: Source::new(main, String::new()),
        }
    }
}

impl World for ScratchWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }
    fn main(&self) -> FileId {
        self.main
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main { Ok(self.source.clone()) } else { Err(FileError::AccessDenied) }
    }
    fn file(&self, _id: FileId) -> FileResult<Bytes> {
        Err(FileError::AccessDenied)
    }
    fn font(&self, _index: usize) -> Option<Font> {
        None
    }
    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

/// Evaluate `src` as the body of a code block `{ src }`; return the repr of
/// the result, or the joined error messages.
pub fn typst_repr(world: &ScratchWorld, src: &str) -> Result<String, String> {
    let wrapped = format!("{{\n{src}\n}}");
    let mut sink = Sink::new();
    let introspector = EmptyIntrospector;
    let context = Context::none();
    let r = typst_eval::eval_string(
        (world as &dyn World).track(),
        world.library(),
        sink.track_mut(),
        introspector.track(),
        context.track(),
        &wrapped,
        SpanMode::Uniform(Span::detached()),
        SyntaxMode::Code,
        Scope::new(),
    );
    match r {
        Ok(v) => Ok(v.repr().to_string()),
        Err(errs) => Err(errs.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; ")),
    }
}
