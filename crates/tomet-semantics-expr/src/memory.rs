//! A resolver over documents held in memory.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tomet_ast::{Block, Document, Tuple};

use super::context::{CacheRequest, PreparedBlocks, Resolver};
use super::error::EvalError;
use super::value::{DirRef, DocRef, EvalValue};

/// Documents and cache entries held in memory.
///
/// `meta` is the document's `::meta` as written, with no settings applied: a
/// `list` field that the document lacks is simply absent here. The vault's
/// resolver, which knows the settings, is what gives the typed view.
#[derive(Default)]
pub struct MemoryResolver {
    docs: BTreeMap<String, Arc<Document>>,
    sources: BTreeMap<String, String>,
    cache: BTreeMap<(String, String, bool), EvalValue>,
    cache_requests: Mutex<Vec<CacheRequest>>,
}

impl MemoryResolver {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an already parsed document at `path`.
    pub fn with_document(mut self, path: &str, doc: Arc<Document>) -> Self {
        self.docs.insert(path.to_string(), doc);
        self
    }

    /// Adds the document read from `source` at `path`.
    pub fn with_source(
        mut self,
        path: &str,
        source: &str,
    ) -> Result<Self, tomet_ast_parser::Error> {
        let doc = tomet_ast_parser::parse_document(source)?;
        self.docs.insert(path.to_string(), Arc::new(doc));
        self.sources.insert(path.to_string(), source.to_string());
        Ok(self)
    }

    /// Registers a non-local (`local: false`) cache entry for `(kind, key)`.
    pub fn with_cache(
        mut self,
        kind: impl Into<String>,
        key: impl Into<String>,
        value: EvalValue,
    ) -> Self {
        self.cache.insert((kind.into(), key.into(), false), value);
        self
    }

    /// Registers a user-local (`local: true`) cache entry for `(kind, key)`.
    pub fn with_local_cache(
        mut self,
        kind: impl Into<String>,
        key: impl Into<String>,
        value: EvalValue,
    ) -> Self {
        self.cache.insert((kind.into(), key.into(), true), value);
        self
    }

    /// Returns all [`CacheRequest`]s observed by [`Resolver::cache`] in call order.
    pub fn cache_requests(&self) -> Vec<CacheRequest> {
        self.cache_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl Resolver for MemoryResolver {
    fn document(&self, doc: &DocRef) -> Result<Arc<Document>, String> {
        self.docs
            .get(&doc.0)
            .cloned()
            .ok_or_else(|| "not found".to_string())
    }

    fn note(&self, name: &str) -> Result<DocRef, String> {
        let stem = |path: &str| {
            path.rsplit('/')
                .next()
                .unwrap_or(path)
                .trim_end_matches(".tmt")
                .to_string()
        };
        self.docs
            .keys()
            .find(|path| path.as_str() == name || stem(path) == name)
            .map(|path| DocRef(path.clone()))
            .ok_or_else(|| "no such note".to_string())
    }

    fn dir_docs(&self, dir: &DirRef) -> Result<Vec<DocRef>, String> {
        let prefix = if dir.0.is_empty() {
            String::new()
        } else {
            format!("{}/", dir.0)
        };
        Ok(self
            .docs
            .keys()
            .filter(|path| path.starts_with(&prefix))
            .map(|path| DocRef(path.clone()))
            .collect())
    }

    fn meta(&self, doc: &DocRef) -> Result<EvalValue, String> {
        let document = self.document(doc)?;
        Ok(match tomet_declaration::document_meta(&document) {
            Some(meta) => EvalValue::from_ast(&meta, doc),
            None => EvalValue::Tuple(Tuple::new()),
        })
    }

    fn source(&self, doc: &DocRef) -> Result<String, String> {
        self.sources
            .get(&doc.0)
            .cloned()
            .ok_or_else(|| "not found".to_string())
    }

    fn prepare_blocks(
        &self,
        _doc: &DocRef,
        blocks: Vec<Block>,
        _includes: &[DocRef],
    ) -> Result<PreparedBlocks, String> {
        // Nothing here evaluates; the blocks come back as they are.
        Ok(PreparedBlocks::clean(blocks))
    }

    fn cache(&self, req: &CacheRequest) -> Result<EvalValue, EvalError> {
        self.cache_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(req.clone());
        self.cache
            .get(&(req.kind.clone(), req.key.clone(), req.local))
            .cloned()
            .ok_or_else(|| {
                if req.local {
                    EvalError::Unresolved(format!(
                        "local cache miss for `cache.{}({:?})`",
                        req.kind, req.key
                    ))
                } else {
                    EvalError::Unresolved(format!(
                        "cache miss for `cache.{}({:?})`",
                        req.kind, req.key
                    ))
                }
            })
    }
}
