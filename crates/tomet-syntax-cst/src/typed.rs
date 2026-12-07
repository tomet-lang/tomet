//! Typed AST wrappers over Rowan's [`SyntaxNode`].

use crate::{SyntaxKind, SyntaxNode, SyntaxToken, TextRange};

pub trait AstNode: Clone {
    fn can_cast(kind: SyntaxKind) -> bool;
    fn cast(syntax: SyntaxNode) -> Option<Self>;
    fn syntax(&self) -> &SyntaxNode;

    fn text_range(&self) -> TextRange {
        self.syntax().text_range()
    }

    fn text(&self) -> String {
        self.syntax().text().to_string()
    }
}

pub trait AstToken: Clone {
    fn can_cast(kind: SyntaxKind) -> bool;
    fn cast(syntax: SyntaxToken) -> Option<Self>;
    fn syntax(&self) -> &SyntaxToken;

    fn text_range(&self) -> TextRange {
        self.syntax().text_range()
    }

    fn text(&self) -> &str {
        self.syntax().text()
    }
}

macro_rules! define_ast_node {
    ($name:ident, $kind:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name {
            syntax: SyntaxNode,
        }

        impl AstNode for $name {
            fn can_cast(kind: SyntaxKind) -> bool {
                kind == SyntaxKind::$kind
            }

            fn cast(syntax: SyntaxNode) -> Option<Self> {
                if Self::can_cast(syntax.kind()) {
                    Some(Self { syntax })
                } else {
                    None
                }
            }

            fn syntax(&self) -> &SyntaxNode {
                &self.syntax
            }
        }
    };
}

define_ast_node!(CstRoot, ROOT);
define_ast_node!(CstBlockNexus, BLOCK_NEXUS);
define_ast_node!(CstParagraph, PARAGRAPH);
define_ast_node!(CstList, LIST);
define_ast_node!(CstListItem, LIST_ITEM);
// Note: `CstCodeBlock` / `CODE_BLOCK` refers to the concrete syntax construct
// (backtick fences), whereas the semantic element sigil is `@raw`.
define_ast_node!(CstCodeBlock, CODE_BLOCK);
define_ast_node!(CstSigil, SIGIL);
define_ast_node!(CstName, NAME);
define_ast_node!(CstFence, FENCE);
define_ast_node!(CstLineMarker, LINE_MARKER);
define_ast_node!(CstInfoString, INFO_STRING);
define_ast_node!(CstCodeLine, CODE_LINE);
define_ast_node!(CstSlot, SLOT);
define_ast_node!(CstArgs, ARGS);
define_ast_node!(CstContent, CONTENT);
define_ast_node!(CstMeta, META);
define_ast_node!(CstSection, SECTION);
define_ast_node!(CstSectionHeading, SECTION_HEADING);
define_ast_node!(CstThematicBreak, THEMATIC_BREAK);
define_ast_node!(CstInlineNexus, INLINE_NEXUS);
define_ast_node!(CstConnect, CONNECT);
define_ast_node!(CstIdGroup, ID_GROUP);
define_ast_node!(CstExpr, EXPR);
define_ast_node!(CstEscape, ESCAPE);
define_ast_node!(CstBody, BODY);
define_ast_node!(CstScope, SCOPE);
define_ast_node!(CstNamedEntry, NAMED_ENTRY);
define_ast_node!(CstPositionalEntry, POSITIONAL_ENTRY);
define_ast_node!(CstError, ERROR);

impl CstRoot {
    /// The top-level sections. Deeper ones are reached through [`CstSection::sections`].
    pub fn sections(&self) -> impl Iterator<Item = CstSection> {
        self.syntax().children().filter_map(CstSection::cast)
    }

    pub fn nexuses(&self) -> impl Iterator<Item = CstBlockNexus> {
        self.syntax().children().filter_map(CstBlockNexus::cast)
    }

    pub fn exprs(&self) -> impl Iterator<Item = CstExpr> {
        self.syntax().children().filter_map(CstExpr::cast)
    }

    pub fn paragraphs(&self) -> impl Iterator<Item = CstParagraph> {
        self.syntax().children().filter_map(CstParagraph::cast)
    }

    pub fn lists(&self) -> impl Iterator<Item = CstList> {
        self.syntax().children().filter_map(CstList::cast)
    }

    pub fn code_blocks(&self) -> impl Iterator<Item = CstCodeBlock> {
        self.syntax().children().filter_map(CstCodeBlock::cast)
    }
}

impl CstBlockNexus {
    pub fn sigil(&self) -> Option<CstSigil> {
        self.syntax().children().find_map(CstSigil::cast)
    }

    pub fn args(&self) -> Option<CstArgs> {
        self.syntax().children().find_map(CstArgs::cast)
    }

    pub fn content(&self) -> Option<CstContent> {
        self.syntax().children().find_map(CstContent::cast)
    }

    pub fn meta(&self) -> Option<CstMeta> {
        self.syntax().children().find_map(CstMeta::cast)
    }

    pub fn connects(&self) -> impl Iterator<Item = CstConnect> {
        self.syntax().children().filter_map(CstConnect::cast)
    }

    pub fn id(&self) -> Option<CstIdGroup> {
        self.syntax().children().find_map(CstIdGroup::cast)
    }
}

impl CstSection {
    pub fn heading(&self) -> Option<CstSectionHeading> {
        self.syntax().children().find_map(CstSectionHeading::cast)
    }

    pub fn level(&self) -> usize {
        self.heading().map_or(0, |h| h.level())
    }

    /// Directly nested sections, i.e. the ones one or more levels deeper.
    pub fn sections(&self) -> impl Iterator<Item = CstSection> {
        self.syntax().children().filter_map(CstSection::cast)
    }
}

impl CstSectionHeading {
    /// The number of leading `=`.
    pub fn level(&self) -> usize {
        self.syntax()
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .take_while(|t| t.kind() == SyntaxKind::EQUAL)
            .count()
    }

    pub fn content(&self) -> Option<CstContent> {
        self.syntax().children().find_map(CstContent::cast)
    }

    pub fn args(&self) -> Option<CstArgs> {
        self.syntax().children().find_map(CstArgs::cast)
    }

    pub fn meta(&self) -> Option<CstMeta> {
        self.syntax().children().find_map(CstMeta::cast)
    }

    pub fn id(&self) -> Option<CstIdGroup> {
        self.syntax().children().find_map(CstIdGroup::cast)
    }

    pub fn body(&self) -> Option<CstBody> {
        self.syntax().children().find_map(CstBody::cast)
    }
}

impl CstInlineNexus {
    pub fn sigil(&self) -> Option<CstSigil> {
        self.syntax().children().find_map(CstSigil::cast)
    }

    pub fn args(&self) -> Option<CstArgs> {
        self.syntax().children().find_map(CstArgs::cast)
    }

    pub fn content(&self) -> Option<CstContent> {
        self.syntax().children().find_map(CstContent::cast)
    }

    pub fn meta(&self) -> Option<CstMeta> {
        self.syntax().children().find_map(CstMeta::cast)
    }

    pub fn connects(&self) -> impl Iterator<Item = CstConnect> {
        self.syntax().children().filter_map(CstConnect::cast)
    }

    pub fn id(&self) -> Option<CstIdGroup> {
        self.syntax().children().find_map(CstIdGroup::cast)
    }
}

impl CstExpr {
    /// The `$name` sigil, present on `$name(args)` call expressions.
    pub fn sigil(&self) -> Option<CstSigil> {
        self.syntax().children().find_map(CstSigil::cast)
    }

    /// The `(args)` group, present on `$name(args)` call expressions.
    pub fn args(&self) -> Option<CstArgs> {
        self.syntax().children().find_map(CstArgs::cast)
    }
}

impl CstConnect {
    pub fn name(&self) -> Option<CstName> {
        self.syntax().children().find_map(CstName::cast)
    }

    pub fn args(&self) -> Option<CstArgs> {
        self.syntax().children().find_map(CstArgs::cast)
    }

    pub fn content(&self) -> Option<CstContent> {
        self.syntax().children().find_map(CstContent::cast)
    }

    pub fn meta(&self) -> Option<CstMeta> {
        self.syntax().children().find_map(CstMeta::cast)
    }

    pub fn id(&self) -> Option<CstIdGroup> {
        self.syntax().children().find_map(CstIdGroup::cast)
    }
}

impl CstListItem {
    pub fn args(&self) -> Option<CstArgs> {
        self.syntax().children().find_map(CstArgs::cast)
    }

    pub fn content(&self) -> Option<CstContent> {
        self.syntax().children().find_map(CstContent::cast)
    }

    pub fn meta(&self) -> Option<CstMeta> {
        self.syntax().children().find_map(CstMeta::cast)
    }

    pub fn id(&self) -> Option<CstIdGroup> {
        self.syntax().children().find_map(CstIdGroup::cast)
    }

    pub fn body(&self) -> Option<CstBody> {
        self.syntax().children().find_map(CstBody::cast)
    }
}

impl CstArgs {
    pub fn entries(&self) -> impl Iterator<Item = CstNamedEntry> {
        self.syntax().children().filter_map(CstNamedEntry::cast)
    }

    /// Direct `SCOPE` children of these arguments.
    pub fn scopes(&self) -> impl Iterator<Item = CstScope> {
        self.syntax().children().filter_map(CstScope::cast)
    }
}

impl CstMeta {
    pub fn entries(&self) -> impl Iterator<Item = CstNamedEntry> {
        self.syntax().children().filter_map(CstNamedEntry::cast)
    }

    /// Direct `SCOPE` children of this `{...}` metadata group.
    pub fn scopes(&self) -> impl Iterator<Item = CstScope> {
        self.syntax().children().filter_map(CstScope::cast)
    }
}

impl CstScope {
    /// The scope name token's text, quotes included when it is a string.
    pub fn name(&self) -> Option<String> {
        self.syntax()
            .children_with_tokens()
            .find_map(|e| e.into_token())
            .filter(|t| !t.kind().is_trivia())
            .map(|t| t.text().to_string())
    }

    /// Direct `NAMED_ENTRY` children of this scope.
    pub fn entries(&self) -> impl Iterator<Item = CstNamedEntry> {
        self.syntax().children().filter_map(CstNamedEntry::cast)
    }

    /// Direct nested `SCOPE` children of this scope.
    pub fn scopes(&self) -> impl Iterator<Item = CstScope> {
        self.syntax().children().filter_map(CstScope::cast)
    }
}

impl CstNamedEntry {
    /// The key token's text, quotes included when it is a string.
    pub fn key(&self) -> Option<String> {
        self.syntax()
            .children_with_tokens()
            .find_map(|e| e.into_token())
            .map(|t| t.text().to_string())
    }

    /// Everything after the first `:` token, trimmed.
    pub fn value_text(&self) -> String {
        let start = self.syntax().text_range().start();
        let colon = self
            .syntax()
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == SyntaxKind::COLON);
        match colon {
            Some(colon) => {
                let text = self.text();
                let offset = usize::from(colon.text_range().end() - start);
                text[offset..].trim().to_string()
            }
            None => String::new(),
        }
    }
}

impl CstName {
    /// Returns the namespace (if any) and the name.
    pub fn parts(&self) -> (Option<String>, String) {
        let mut segments: Vec<String> = Vec::new();
        let mut current = String::new();
        for token in self
            .syntax()
            .children_with_tokens()
            .filter_map(|e| e.into_token())
        {
            if token.kind() == SyntaxKind::DOT {
                if current
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                {
                    segments.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                    break;
                }
            } else {
                current.push_str(token.text());
            }
        }
        if current
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        {
            segments.push(current);
        }
        let name = segments.pop().unwrap_or_default();
        let namespace = if segments.is_empty() {
            None
        } else {
            Some(segments.join("."))
        };
        (namespace, name)
    }
}

impl CstSigil {
    pub fn name(&self) -> Option<CstName> {
        self.syntax().children().find_map(CstName::cast)
    }
}

/// What a slot (`SLOT`) is, told by what stands right after its `<`: nothing, `?` or `$`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CstSlotMark {
    /// `<PATH>`: no mark. A label for the reader, which is running text.
    Label,
    /// `<?matcher(args){meta}>[content]`: the `?` mark. A hole.
    Hole,
    /// `<$type(args)>`: the `$` mark. A type slot for a value of the type written.
    TypeSlot,
}

impl CstSlotMark {
    /// The mark that a token of `kind` right after a `<` makes: no token of a mark is no mark.
    pub fn of_token(kind: Option<SyntaxKind>) -> Self {
        match kind {
            Some(SyntaxKind::QUESTION) => Self::Hole,
            Some(SyntaxKind::DOLLAR) => Self::TypeSlot,
            _ => Self::Label,
        }
    }

    /// Whether a slot with this mark is a nexus in the tree, standing in an `INLINE_NEXUS` or a
    /// `BLOCK_NEXUS` like `@name(...)`; a label is a span of running text.
    pub fn is_nexus(self) -> bool {
        self != Self::Label
    }
}

impl CstSlot {
    pub fn name(&self) -> Option<CstName> {
        self.syntax().children().find_map(CstName::cast)
    }

    /// The slot's mark: what follows its `<`.
    pub fn mark(&self) -> CstSlotMark {
        let after_lt = self.syntax().children_with_tokens().nth(1);
        CstSlotMark::of_token(after_lt.map(|e| e.kind()))
    }
}

impl CstFence {
    /// The number of delimiter characters in the fence.
    pub fn count(&self) -> usize {
        usize::from(self.syntax().text().len())
    }
}

impl CstInfoString {
    /// The language tag (first word) in the info string, if any.
    pub fn lang(&self) -> Option<String> {
        self.text().split_whitespace().next().map(|s| s.to_string())
    }
}

/// The structured parts of a [`CstCodeLine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLineParts {
    /// Margin prefix text (container `MARGIN` tokens and indentation before line marker or content).
    pub margin_prefix: String,
    /// The line marker (`LINE_MARKER`), if present on this line.
    pub line_marker: Option<CstLineMarker>,
    /// The line's body text (after margin, marker and separator space, excluding newline).
    pub body: String,
    /// Byte offset where body content begins in the source, or None if body is empty.
    pub body_start: Option<usize>,
    /// Byte offset where body content ends in the source.
    pub body_end: usize,
}

impl CstCodeLine {
    /// The line marker (`` `` ``), if present.
    pub fn line_marker(&self) -> Option<CstLineMarker> {
        self.syntax().children().find_map(CstLineMarker::cast)
    }

    /// Deconstructs this code line into its constituent parts: container margin prefix,
    /// optional line marker, optional separator space, and body content text and offsets.
    ///
    /// If in a `|` run (`req_markers > 0`), requires at least `req_markers` margin tokens,
    /// returning `None` if fewer are present.
    pub fn parts(&self, req_markers: usize) -> Option<CodeLineParts> {
        let node = self.syntax();
        let range = node.text_range();
        let line_start = usize::from(range.start());
        let line_end = usize::from(range.end());
        let mut elements = node.children_with_tokens();
        let has_line_marker = self.line_marker().is_some();
        let mut margin_prefix = String::new();

        if has_line_marker {
            let mut margin_count = 0;
            let mut marker_end = line_start;
            let mut marker_node = None;
            for elem in elements.by_ref() {
                match elem {
                    rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::MARGIN => {
                        margin_count += 1;
                        margin_prefix.push_str(t.text());
                    }
                    rowan::NodeOrToken::Node(n) if n.kind() == SyntaxKind::LINE_MARKER => {
                        marker_end = usize::from(n.text_range().end());
                        marker_node = CstLineMarker::cast(n);
                        break;
                    }
                    elem => {
                        margin_prefix.push_str(elem.to_string().as_str());
                    }
                }
            }
            if margin_count < req_markers {
                return None;
            }
            let next = elements.next();
            Some(collect_line_content(
                margin_prefix,
                marker_node,
                next,
                elements,
                true,
                marker_end,
                line_end,
            ))
        } else {
            let mut margin_count = 0;
            while margin_count < req_markers {
                let elem = elements.next()?;
                margin_prefix.push_str(elem.to_string().as_str());
                if elem.kind() == SyntaxKind::MARGIN {
                    margin_count += 1;
                }
            }
            let next = elements.next();
            Some(collect_line_content(
                margin_prefix,
                None,
                next,
                elements,
                req_markers > 0,
                line_start,
                line_end,
            ))
        }
    }
}

fn collect_line_content(
    margin_prefix: String,
    line_marker: Option<CstLineMarker>,
    first_after_marker: Option<rowan::NodeOrToken<SyntaxNode, SyntaxToken>>,
    elements: impl Iterator<Item = rowan::NodeOrToken<SyntaxNode, SyntaxToken>>,
    drop_one_space: bool,
    fallback_start: usize,
    line_end: usize,
) -> CodeLineParts {
    let mut body = String::new();
    let mut body_start = None;
    let mut next_elem = first_after_marker;

    if drop_one_space
        && let Some(rowan::NodeOrToken::Token(ref token)) = next_elem
        && token.kind() == SyntaxKind::WHITESPACE
        && token.text().starts_with(' ')
    {
        let text = token.text();
        if text.len() > 1 {
            body_start = Some(usize::from(token.text_range().start()) + 1);
            body.push_str(&text[1..]);
        }
        next_elem = None;
    }

    let mut current = next_elem;
    for elem in std::iter::from_fn(|| current.take()).chain(elements) {
        if let rowan::NodeOrToken::Token(token) = elem {
            if token.kind() == SyntaxKind::NEWLINE {
                break;
            }
            if body_start.is_none() {
                body_start = Some(usize::from(token.text_range().start()));
            }
            body.push_str(token.text());
        }
    }

    let b_start = body_start.unwrap_or(fallback_start.min(line_end));
    let body_end = body_start.map_or(b_start, |s| s + body.len());
    CodeLineParts {
        margin_prefix,
        line_marker,
        body,
        body_start,
        body_end,
    }
}

impl CstLineMarker {
    /// The backtick tokens forming the marker.
    pub fn backticks(&self) -> impl Iterator<Item = SyntaxToken> {
        self.syntax()
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == SyntaxKind::BACKTICK)
    }
}

impl CstCodeBlock {
    /// How many `|` runs this code block stands inside.
    pub fn pipe_depth(&self) -> usize {
        crate::pipe_depth(self.syntax())
    }

    pub fn opening_fence(&self) -> Option<CstFence> {
        self.syntax().children().find_map(CstFence::cast)
    }

    pub fn info_string(&self) -> Option<CstInfoString> {
        self.syntax().children().find_map(CstInfoString::cast)
    }

    pub fn lines(&self) -> impl Iterator<Item = CstCodeLine> {
        self.syntax().children().filter_map(CstCodeLine::cast)
    }

    pub fn closing_fence(&self) -> Option<CstFence> {
        self.syntax().children().filter_map(CstFence::cast).nth(1)
    }

    /// Whether this block is a line-raw construct (`` `` `` at start of each line).
    pub fn is_line_raw(&self) -> bool {
        self.syntax()
            .first_child()
            .is_some_and(|c| c.kind() == SyntaxKind::CODE_LINE)
    }
}

impl CstThematicBreak {
    pub fn opening_fence(&self) -> Option<CstFence> {
        self.syntax().children().find_map(CstFence::cast)
    }

    pub fn content(&self) -> Option<CstContent> {
        self.syntax().children().find_map(CstContent::cast)
    }

    pub fn closing_fence(&self) -> Option<CstFence> {
        self.syntax().children().filter_map(CstFence::cast).nth(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GreenNodeBuilder, SyntaxNode};

    fn build_scope(builder: &mut GreenNodeBuilder, name: &str, nested: Option<&str>) {
        builder.start_node(SyntaxKind::SCOPE.into());
        builder.token(SyntaxKind::IDENT.into(), name);
        builder.token(SyntaxKind::WHITESPACE.into(), " ");
        builder.token(SyntaxKind::L_BRACE.into(), "{");
        if let Some(child_name) = nested {
            builder.start_node(SyntaxKind::SCOPE.into());
            builder.token(SyntaxKind::IDENT.into(), child_name);
            builder.token(SyntaxKind::L_BRACE.into(), "{");
            builder.token(SyntaxKind::R_BRACE.into(), "}");
            builder.finish_node();
        }
        builder.token(SyntaxKind::R_BRACE.into(), "}");
        builder.finish_node();
    }

    #[test]
    fn args_and_meta_expose_direct_scopes() {
        let mut builder = GreenNodeBuilder::new();
        builder.start_node(SyntaxKind::ROOT.into());
        builder.start_node(SyntaxKind::BLOCK_NEXUS.into());

        builder.start_node(SyntaxKind::ARGS.into());
        builder.token(SyntaxKind::L_PAREN.into(), "(");
        builder.start_node(SyntaxKind::NAMED_ENTRY.into());
        builder.token(SyntaxKind::IDENT.into(), "plain");
        builder.token(SyntaxKind::COLON.into(), ":");
        builder.token(SyntaxKind::INT_NUMBER.into(), "1");
        builder.finish_node();
        build_scope(&mut builder, "url", Some("wiki"));
        builder.token(SyntaxKind::R_PAREN.into(), ")");
        builder.finish_node();

        builder.start_node(SyntaxKind::META.into());
        builder.token(SyntaxKind::L_BRACE.into(), "{");
        build_scope(&mut builder, "first", None);
        build_scope(&mut builder, "second", Some("inner"));
        builder.token(SyntaxKind::R_BRACE.into(), "}");
        builder.finish_node();

        builder.finish_node();
        builder.finish_node();

        let root = SyntaxNode::new_root(builder.finish());
        let nexus = CstRoot::cast(root)
            .unwrap()
            .nexuses()
            .next()
            .expect("block nexus");

        let args = nexus.args().expect("args");
        let arg_scopes: Vec<CstScope> = args.scopes().collect();
        assert_eq!(arg_scopes.len(), 1);
        assert_eq!(arg_scopes[0].name().as_deref(), Some("url"));
        let nested: Vec<String> = arg_scopes[0].scopes().filter_map(|s| s.name()).collect();
        assert_eq!(nested, ["wiki"]);

        let meta = nexus.meta().expect("meta");
        let meta_scope_names: Vec<String> = meta.scopes().filter_map(|s| s.name()).collect();
        assert_eq!(meta_scope_names, ["first", "second"]);
    }
}
