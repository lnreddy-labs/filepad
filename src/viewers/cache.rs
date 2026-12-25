use crate::document::{Document, FileKind};
use crate::formats::{
    JsonError, JsonTreeRow, JsonValidation, MarkdownBlock, ParsedLog, StructuredValidation,
    TableData, flatten_json, parse_log, parse_markdown, parse_table, sniff_delimiter,
    validate_json, validate_toml, validate_xml, validate_yaml,
};
use std::collections::HashMap;

/// Cached parsed representation of JSON documents keyed by `(doc.id, doc.revision)`.
#[derive(Debug, Clone)]
pub struct CachedJson {
    pub validation: JsonValidation,
    pub tree: Result<Vec<JsonTreeRow>, JsonError>,
}

/// Per-document parsed view caches keyed by `(doc.id, doc.revision)`.
#[derive(Debug, Default)]
pub struct ViewCache {
    json: HashMap<u64, (u64, CachedJson)>,
    markdown: HashMap<u64, (u64, Vec<MarkdownBlock>)>,
    table: HashMap<u64, (u64, TableData)>,
    log: HashMap<u64, (u64, ParsedLog)>,
    structured: HashMap<u64, (u64, StructuredValidation)>,
}

impl ViewCache {
    pub fn ensure_for_doc(&mut self, doc: &Document) {
        match doc.kind {
            FileKind::Json => {
                let stale = self
                    .json
                    .get(&doc.id)
                    .is_none_or(|(rev, _)| *rev != doc.revision);
                if stale {
                    let cached = CachedJson {
                        validation: validate_json(&doc.text),
                        tree: flatten_json(&doc.text, 500),
                    };
                    self.json.insert(doc.id, (doc.revision, cached));
                }
            }
            FileKind::Markdown => {
                let stale = self
                    .markdown
                    .get(&doc.id)
                    .is_none_or(|(rev, _)| *rev != doc.revision);
                if stale {
                    let blocks = parse_markdown(&doc.text);
                    self.markdown.insert(doc.id, (doc.revision, blocks));
                }
            }
            FileKind::Csv | FileKind::Tsv => {
                let stale = self
                    .table
                    .get(&doc.id)
                    .is_none_or(|(rev, _)| *rev != doc.revision);
                if stale {
                    let delim = if doc.kind == FileKind::Tsv {
                        '\t'
                    } else {
                        sniff_delimiter(&doc.text)
                    };
                    let data = parse_table(&doc.text, Some(delim), 300);
                    self.table.insert(doc.id, (doc.revision, data));
                }
            }
            FileKind::Log => {
                let stale = self
                    .log
                    .get(&doc.id)
                    .is_none_or(|(rev, _)| *rev != doc.revision);
                if stale {
                    let parsed = parse_log(&doc.text);
                    self.log.insert(doc.id, (doc.revision, parsed));
                }
            }
            FileKind::Yaml | FileKind::Toml | FileKind::Xml => {
                let stale = self
                    .structured
                    .get(&doc.id)
                    .is_none_or(|(rev, _)| *rev != doc.revision);
                if stale {
                    let validation = match doc.kind {
                        FileKind::Yaml => validate_yaml(&doc.text),
                        FileKind::Toml => validate_toml(&doc.text),
                        FileKind::Xml => validate_xml(&doc.text),
                        _ => unreachable!(),
                    };
                    self.structured.insert(doc.id, (doc.revision, validation));
                }
            }
            _ => {}
        }
    }

    pub fn remove_doc(&mut self, doc_id: u64) {
        self.json.remove(&doc_id);
        self.markdown.remove(&doc_id);
        self.table.remove(&doc_id);
        self.log.remove(&doc_id);
        self.structured.remove(&doc_id);
    }

    pub fn get_json(&self, doc: &Document) -> Option<&CachedJson> {
        self.json
            .get(&doc.id)
            .filter(|(rev, _)| *rev == doc.revision)
            .map(|(_, data)| data)
    }

    pub fn get_markdown(&self, doc: &Document) -> Option<&[MarkdownBlock]> {
        self.markdown
            .get(&doc.id)
            .filter(|(rev, _)| *rev == doc.revision)
            .map(|(_, data)| data.as_slice())
    }

    pub fn get_table(&self, doc: &Document) -> Option<&TableData> {
        self.table
            .get(&doc.id)
            .filter(|(rev, _)| *rev == doc.revision)
            .map(|(_, data)| data)
    }

    pub fn get_log(&self, doc: &Document) -> Option<&ParsedLog> {
        self.log
            .get(&doc.id)
            .filter(|(rev, _)| *rev == doc.revision)
            .map(|(_, data)| data)
    }

    pub fn get_structured(&self, doc: &Document) -> Option<&StructuredValidation> {
        self.structured
            .get(&doc.id)
            .filter(|(rev, _)| *rev == doc.revision)
            .map(|(_, data)| data)
    }
}
