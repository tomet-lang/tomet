//! The standard attributes, and what is fixed about each: how many may be written, where, and
//! what its positional arguments are called.

/// A standard attribute: what `::name` can be, for a name the language gives a meaning.
///
/// Closed on purpose. The standard attributes are the language's own, and a host matches on
/// this to do what only it knows (a `.tmt` binds a vocabulary for `Use`, a vault reads `Workspace`);
/// a vocabulary's own `::name` is an entry of its `::attribute` table, and is not here.
///
/// Every name is singular. An attribute is a node of the document's tree: `::field` is the
/// `field` node, and the fields it holds are its children, written grouped under the parent
/// (`::field(author: ( type: string ))`). The plural spellings
/// (`::fields`, `::macros`, ...) are retired; see [`AttributeKind::retired`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AttributeKind {
    /// `::kind(name, 2)`: what kind of document this is, and the version of that kind's definition.
    Kind,
    /// `::id(std.config)`: the identity of this document, unique across the documents of a vault.
    Id,
    /// `::version(1.0)`: the language version the document is written in.
    Version,
    /// `::profile(oneline, standalone)`: the subsets of tomet the document promises to stay inside. A profile
    /// never changes what the document means; see [`Profile`](crate::Profile).
    Profile,
    /// `::meta(title: T, ...)`: information about the document: its free attributes, as `name: value` entries.
    Meta,
    /// `::format(table: (max_col_width: 50))`: how documents are formatted: the rules `tomet format` and
    /// the printers follow.
    Format,
    /// `::field(author: (type: string, about: "about"))`: a `::meta` field the vault, a folder or a
    /// document declares: its type and shape.
    Field,
    /// `::workspace(ignore: ("target"))`: which paths are part of the vault. Written in `vault.ctmt` alone.
    Workspace,
    /// `::cache(dir: ".tomet/cache", local: true)`: where cached expression values live. Written in `vault.ctmt` alone.
    Cache,
    /// `::export(type, path)`: where and in which formats this document is exported.
    Export,
    /// Two things, told apart by its form: `::blueprint(kind)` is the header of a
    /// blueprint document: what `tomet new` makes a document of that kind from. `::blueprint(name: @file(path))`
    /// registers the blueprint file `path` under `name` in `vault.ctmt`.
    ///
    /// The registered name must be the name the file gives itself (`::blueprint(name)`); `tomet check`
    /// reports one that is not. The value is `@file`, not a new element: it is a link `tomet` already
    /// tracks and can rewrite when the file moves.
    Blueprint,
    /// Two things, told apart by its form: `::vocabulary(ns, version: "0.1.0")` is the header of a vocabulary
    /// document, and `::vocabulary(@file(path), ...)` registers vocabulary files in `vault.ctmt`.
    /// Each vocabulary file names its own namespace and version in its header.
    Vocabulary,
    /// Two things, told apart by its form: `::dictionary(name)` is the header of a dictionary document
    /// (the name its terms are mentioned by, `@term(name#id)`); `::dictionary(name: @file(path))` registers
    /// the file in `vault.ctmt`, with the path relative to the vault root.
    Dictionary,
    /// `::migration(...)`: the settings of the migration tool. `tomet` reads nothing from it; it is
    /// registered so that `vault.ctmt` may carry it until the tool declares its own vocabulary.
    Migration,
    /// `::macro(name: "template")`: a macro this document or vault defines.
    Macro,
    /// `::var(name: (type: string, default: x, about: "about"))`: a variable this document or vault declares.
    Var,
    /// `::use(ns, 3)`: brings a vocabulary into scope.
    Use,
    /// `::element(name: (placement: block, about: "about"))`: the `@name` elements a vocabulary
    /// declares.
    Element,
    /// `::attribute(name: (singleton: true, about: "about"))`: the `::name` attributes a vocabulary
    /// declares -- what a document says about itself in the vocabulary's terms.
    Attribute,
    /// `::constructor(name: (about: "about", args: (...)))`: a constructor a vocabulary declares.
    Constructor,
    /// `::type(name: ...)`: a reusable type definition declared in a blueprint document.
    Type,
}

/// How many times an attribute may be written in one document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cardinality {
    /// At most once: a second `::kind` or `::meta` is a mistake.
    Once,
    /// As often as needed: `::use` brings in one vocabulary each, and `::element` declares elements.
    /// are one attribute per field. A path in the head is what makes several attributes one tree.
    Many,
}

/// Where an attribute may be written: the set of [`Host`]s that admit it.
///
/// This is data, not structure. Opening an attribute to another host is a change of this value
/// and of nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    tmt: bool,
    ctmt: bool,
    vault: bool,
}

/// What attributes are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
    /// A `.tmt` document.
    Tmt,
    /// A `.ctmt` file, standalone data whatever directory it sits in.
    Ctmt,
    /// The vault's own file, `vault.ctmt`: cotomet data whose declarations are the vault's.
    ///
    /// A host of its own although it is written in cotomet, because what it may say is not what
    /// any other `.ctmt` may say: what governs the whole vault (`::workspace`, `::cache`) and
    /// the registrations of the vault's files (`::blueprint(name: @file(...))`) are written here
    /// and nowhere else, and what a vault says about its documents (`::field`) is written here
    /// and in documents, never in another `.ctmt`.
    Vault,
}

impl Scope {
    /// In a `.tmt` document.
    pub const TMT: Scope = Scope {
        tmt: true,
        ctmt: false,
        vault: false,
    };
    /// In a `.ctmt` file other than the vault's. No standard attribute is written there alone; a
    /// vocabulary's attribute is when it declares `host: ctmt`.
    pub const CTMT: Scope = Scope {
        tmt: false,
        ctmt: true,
        vault: false,
    };
    /// In the vault's file, `vault.ctmt`.
    pub const VAULT: Scope = Scope {
        tmt: false,
        ctmt: false,
        vault: true,
    };
    /// Anywhere: what a file says about itself.
    pub const ALL: Scope = Scope::TMT.or(Scope::CTMT).or(Scope::VAULT);

    /// The hosts of `self` and those of `other`.
    pub const fn or(self, other: Scope) -> Scope {
        Scope {
            tmt: self.tmt || other.tmt,
            ctmt: self.ctmt || other.ctmt,
            vault: self.vault || other.vault,
        }
    }

    /// Whether an attribute of this scope may be written in `host`.
    pub fn allows(self, host: Host) -> bool {
        match host {
            Host::Tmt => self.tmt,
            Host::Ctmt => self.ctmt,
            Host::Vault => self.vault,
        }
    }

    /// The files an attribute of this scope may be written in, as a message names them:
    /// "a `.ctmt` file".
    pub fn files(self) -> &'static str {
        match (self.tmt, self.ctmt, self.vault) {
            (true, true, true) => "a `.tmt` document or a `.ctmt` file",
            (true, true, false) => "a `.tmt` document or a `.ctmt` file other than `vault.ctmt`",
            (true, false, true) => "a `.tmt` document or `vault.ctmt`",
            (true, false, false) => "a `.tmt` document",
            (false, true, true) => "a `.ctmt` file",
            (false, true, false) => "a `.ctmt` file other than `vault.ctmt`",
            (false, false, true) => "`vault.ctmt`",
            (false, false, false) => "no file",
        }
    }
}

/// What a standard attribute is written with: what its `(...)` holds. No attribute takes `{...}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// `::kind(config, 2)`: `(args)` bound to the attribute's positional slots, unless the
    /// declaration has a header of its own ([`Spec::own_header`]), where the registration form
    /// registers files: `::dictionary(tomet)` is the header of a dictionary and
    /// `::dictionary(tomet: @file(...))` registers one, while `::vocabulary(ns, version: "0.1.0")` is
    /// the header of a vocabulary and `::vocabulary(@file(...))` registers vocabulary files. A
    /// blueprint's header says what it is about itself in the same `(...)`:
    /// `::blueprint(writ, version: "1.0.0")`.
    Args,
    /// `::meta(title: T)` or `::field(author: (type: string))`: a tree of entries, written as named
    /// arguments of the declaration.
    Entries,
}

/// What is fixed about one standard attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    pub kind: AttributeKind,
    /// The name after `::`.
    pub name: &'static str,
    /// What the positional arguments are called, in order: `::kind(config, 2)` is `kind` and
    /// `version`. Once, here, for every host that reads an attribute.
    pub positional: &'static [&'static str],
    pub cardinality: Cardinality,
    /// Whether the form that names the document itself may be written once, even
    /// though the attribute as a whole is [`Cardinality::Many`]: `::blueprint(daily)` is the
    /// header of a blueprint and `::blueprint(daily: @file(...))` one of many registrations;
    /// `::vocabulary(ns, version: "0.1.0")` is the header of a vocabulary and
    /// `::vocabulary(@file(...))` one of many registrations.
    pub own_header: bool,
    /// Where it may be written. For an attribute with a header of its own, where the header may
    /// be written: a registration is always the vault's ([`REGISTRATION`]).
    pub scope: Scope,
    /// What it is written with: whether `(...)` holds entries and whether it takes a `{...}`.
    pub shape: Shape,
}

/// Where a registration (`::blueprint(name: @file(...))`, `::vocabulary(@file(...))`,
/// `::dictionary(name: @file(...))`) may be written: the vault's file alone. Which files a vault
/// is read with is the vault's to say once, for all of its documents; a folder or a document that
/// registered its own would make two documents of one vault read the same name differently.
pub const REGISTRATION: Scope = Scope::VAULT;

/// What a trailing `[...]` on an attribute would become.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prose {
    /// It would be the attribute's `about:` entry.
    About,
    /// It would be the whole value.
    Value,
    /// The attribute takes none.
    None,
}

const fn spec(
    kind: AttributeKind,
    name: &'static str,
    cardinality: Cardinality,
    scope: Scope,
    shape: Shape,
) -> Spec {
    Spec {
        kind,
        name,
        positional: &[],
        cardinality,
        own_header: false,
        scope,
        shape,
    }
}

/// Every standard attribute, in the order they are listed to people.
const SPECS: [Spec; 21] = [
    Spec {
        // The second slot is the version of that kind's definition, a `version`, and may be
        // left out. The validator checks the value; nothing reads it yet.
        positional: &["kind", "version"],
        ..spec(
            AttributeKind::Kind,
            "kind",
            Cardinality::Once,
            Scope::ALL,
            Shape::Args,
        )
    },
    Spec {
        // The identity itself. Dots are part of it (`std.config`, `doc-kWBcIUUz`): it is one bare
        // argument.
        positional: &["id"],
        ..spec(
            AttributeKind::Id,
            "id",
            Cardinality::Once,
            Scope::ALL,
            Shape::Args,
        )
    },
    Spec {
        positional: &["version"],
        ..spec(
            AttributeKind::Version,
            "version",
            Cardinality::Once,
            Scope::ALL,
            Shape::Args,
        )
    },
    // Bare names, one or more, in no particular order: `::profile(oneline, standalone)`. There is
    // no slot to name them after, so the arguments are read as they were written. `oneline` and
    // `standalone` mean nothing yet for a `.ctmt` file; opening it is this value and nothing else.
    spec(
        AttributeKind::Profile,
        "profile",
        Cardinality::Once,
        Scope::TMT,
        Shape::Args,
    ),
    spec(
        AttributeKind::Meta,
        "meta",
        Cardinality::Once,
        Scope::ALL,
        Shape::Entries,
    ),
    spec(
        AttributeKind::Format,
        "format",
        Cardinality::Many,
        Scope::ALL,
        Shape::Entries,
    ),
    spec(
        AttributeKind::Field,
        "field",
        Cardinality::Many,
        Scope::TMT.or(Scope::VAULT),
        Shape::Entries,
    ),
    spec(
        AttributeKind::Workspace,
        "workspace",
        Cardinality::Many,
        Scope::VAULT,
        Shape::Entries,
    ),
    spec(
        AttributeKind::Cache,
        "cache",
        Cardinality::Once,
        Scope::VAULT,
        Shape::Entries,
    ),
    spec(
        AttributeKind::Export,
        "export",
        Cardinality::Once,
        Scope::TMT,
        Shape::Entries,
    ),
    Spec {
        // The kind the blueprint produces. `target` and not `kind`: `::kind(blueprint)` sits
        // directly above it, and `kind` there would mean the output's kind while `::kind` means
        // this file's.
        positional: &["target"],
        own_header: true,
        ..spec(
            AttributeKind::Blueprint,
            "blueprint",
            Cardinality::Many,
            Scope::TMT.or(Scope::CTMT),
            Shape::Args,
        )
    },
    Spec {
        positional: &["namespace"],
        own_header: true,
        ..spec(
            AttributeKind::Vocabulary,
            "vocabulary",
            Cardinality::Many,
            Scope::TMT,
            Shape::Args,
        )
    },
    Spec {
        // The name the dictionary is mentioned by: `@term(tomet#id)` names it `tomet`.
        positional: &["name"],
        own_header: true,
        ..spec(
            AttributeKind::Dictionary,
            "dictionary",
            Cardinality::Many,
            Scope::TMT,
            Shape::Args,
        )
    },
    // `tomet` reads nothing from it; the vault carries it for the migration tool.
    spec(
        AttributeKind::Migration,
        "migration",
        Cardinality::Once,
        Scope::VAULT,
        Shape::Entries,
    ),
    spec(
        AttributeKind::Macro,
        "macro",
        Cardinality::Many,
        Scope::ALL,
        Shape::Entries,
    ),
    spec(
        AttributeKind::Var,
        "var",
        Cardinality::Many,
        Scope::ALL,
        Shape::Entries,
    ),
    Spec {
        // The namespace to bring into scope. The vault says where it lives, so this names it, not
        // its file. The second slot is the version wanted, a `version`, and may be left out.
        //
        // One per vocabulary brought in; the two axes -- where it may sit and how often -- are
        // independent, and this is the proof.
        positional: &["target", "version"],
        ..spec(
            AttributeKind::Use,
            "use",
            Cardinality::Many,
            Scope::ALL,
            Shape::Args,
        )
    },
    spec(
        AttributeKind::Element,
        "element",
        Cardinality::Many,
        Scope::TMT,
        Shape::Entries,
    ),
    spec(
        AttributeKind::Attribute,
        "attribute",
        Cardinality::Many,
        Scope::TMT,
        Shape::Entries,
    ),
    spec(
        AttributeKind::Constructor,
        "constructor",
        Cardinality::Many,
        Scope::TMT,
        Shape::Entries,
    ),
    spec(
        AttributeKind::Type,
        "type",
        Cardinality::Many,
        Scope::TMT.or(Scope::CTMT),
        Shape::Entries,
    ),
];

/// The plural spellings the singular attributes replaced, and the name that replaces each.
const RETIRED: [(&str, AttributeKind); 7] = [
    ("fields", AttributeKind::Field),
    ("macros", AttributeKind::Macro),
    ("vars", AttributeKind::Var),
    ("vocabularies", AttributeKind::Vocabulary),
    ("blueprints", AttributeKind::Blueprint),
    ("dictionaries", AttributeKind::Dictionary),
    ("elements", AttributeKind::Element),
];

impl AttributeKind {
    /// Every standard attribute.
    pub const ALL: [AttributeKind; 21] = [
        AttributeKind::Kind,
        AttributeKind::Id,
        AttributeKind::Version,
        AttributeKind::Profile,
        AttributeKind::Meta,
        AttributeKind::Format,
        AttributeKind::Field,
        AttributeKind::Workspace,
        AttributeKind::Cache,
        AttributeKind::Export,
        AttributeKind::Blueprint,
        AttributeKind::Vocabulary,
        AttributeKind::Dictionary,
        AttributeKind::Migration,
        AttributeKind::Macro,
        AttributeKind::Var,
        AttributeKind::Use,
        AttributeKind::Element,
        AttributeKind::Attribute,
        AttributeKind::Constructor,
        AttributeKind::Type,
    ];

    /// What is fixed about this attribute.
    pub fn spec(self) -> &'static Spec {
        SPECS
            .iter()
            .find(|spec| spec.kind == self)
            .expect("every AttributeKind has a Spec")
    }

    /// The name after `::`.
    pub fn name(self) -> &'static str {
        self.spec().name
    }

    /// The standard attribute a bare name stands for.
    pub fn from_name(name: &str) -> Option<AttributeKind> {
        SPECS
            .iter()
            .find(|spec| spec.name == name)
            .map(|spec| spec.kind)
    }

    /// The attribute that replaced `name`, when `name` is a plural spelling that is retired:
    /// `fields` is `field`, `vocabularies` is `vocabulary`. A retired name is not an attribute any
    /// more ([`from_name`](AttributeKind::from_name) does not find it); this is what lets a checker say
    /// what to write instead of only that the name is unknown.
    pub fn retired(name: &str) -> Option<AttributeKind> {
        RETIRED
            .iter()
            .find(|(retired, _)| *retired == name)
            .map(|(_, kind)| *kind)
    }

    /// What its positional arguments are called, in order.
    pub fn positional_keys(self) -> &'static [&'static str] {
        self.spec().positional
    }

    /// Whether at most one may be written in a document.
    pub fn is_singleton(self) -> bool {
        self.spec().cardinality == Cardinality::Once
    }

    /// What it is written with.
    pub fn shape(self) -> Shape {
        self.spec().shape
    }

    /// What a trailing `[...]` on this attribute, written with a path, becomes.
    pub fn prose(self) -> Prose {
        match self {
            AttributeKind::Field
            | AttributeKind::Var
            | AttributeKind::Element
            | AttributeKind::Attribute
            | AttributeKind::Constructor => Prose::About,
            AttributeKind::Macro => Prose::Value,
            _ => Prose::None,
        }
    }

    /// Whether it may be written in `host`.
    pub fn allowed_in(self, host: Host) -> bool {
        self.spec().scope.allows(host)
    }
}

impl std::fmt::Display for AttributeKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_attribute_has_one_spec_and_is_found_by_its_name() {
        assert_eq!(SPECS.len(), AttributeKind::ALL.len());
        for (kind, spec) in AttributeKind::ALL.into_iter().zip(&SPECS) {
            assert_eq!(kind, spec.kind, "the two lists are in the same order");
            assert_eq!(AttributeKind::from_name(kind.name()), Some(kind));
            assert_eq!(kind.spec().kind, kind);
        }
        assert_eq!(AttributeKind::from_name("callout"), None);
        assert_eq!(AttributeKind::from_name("rule"), None);
        assert_eq!(AttributeKind::from_name("data"), None);
    }

    #[test]
    fn every_attribute_is_singular_and_the_plurals_are_retired() {
        for (retired, instead) in RETIRED {
            assert_eq!(AttributeKind::from_name(retired), None, "{retired}");
            assert_eq!(AttributeKind::retired(retired), Some(instead));
            assert_eq!(
                format!("{}s", instead.name()).replace("ys", "ies"),
                retired,
                "{retired} is the plural of {instead}"
            );
        }
        assert_eq!(AttributeKind::retired("field"), None);
        assert_eq!(AttributeKind::retired("callout"), None);
    }

    #[test]
    fn the_signatures_are_the_ones_the_language_has_always_had() {
        assert_eq!(AttributeKind::Kind.positional_keys(), ["kind", "version"]);
        assert_eq!(AttributeKind::Id.positional_keys(), ["id"]);
        assert_eq!(AttributeKind::Version.positional_keys(), ["version"]);
        assert_eq!(AttributeKind::Use.positional_keys(), ["target", "version"]);
        assert_eq!(AttributeKind::Blueprint.positional_keys(), ["target"]);
        assert_eq!(AttributeKind::Vocabulary.positional_keys(), ["namespace"]);
        assert_eq!(AttributeKind::Dictionary.positional_keys(), ["name"]);
        assert!(AttributeKind::Meta.positional_keys().is_empty());
        // Its arguments are names, not slots.
        assert!(AttributeKind::Profile.positional_keys().is_empty());
    }

    #[test]
    fn the_ones_that_hold_entries_have_no_positional_slot() {
        // The ones that hold entries have no positional slot to bind them to.
        for kind in AttributeKind::ALL {
            if kind.shape() == Shape::Entries {
                assert!(kind.positional_keys().is_empty(), "{kind}");
            }
        }
    }

    #[test]
    fn what_governs_the_whole_vault_is_written_in_vault_ctmt_alone() {
        let vault_alone: Vec<AttributeKind> = AttributeKind::ALL
            .into_iter()
            .filter(|k| k.spec().scope == Scope::VAULT)
            .collect();
        assert_eq!(
            vault_alone,
            [
                AttributeKind::Workspace,
                AttributeKind::Cache,
                AttributeKind::Migration
            ]
        );
        assert_eq!(REGISTRATION, Scope::VAULT);
    }

    #[test]
    fn what_a_document_says_about_itself_is_written_once() {
        let once: Vec<AttributeKind> = AttributeKind::ALL
            .into_iter()
            .filter(|k| k.is_singleton())
            .collect();
        assert_eq!(
            once,
            [
                AttributeKind::Kind,
                AttributeKind::Id,
                AttributeKind::Version,
                AttributeKind::Profile,
                AttributeKind::Meta,
                AttributeKind::Cache,
                AttributeKind::Export,
                AttributeKind::Migration
            ]
        );
        // Three of the many have a header of their own, which is written once.
        let own_header: Vec<AttributeKind> = AttributeKind::ALL
            .into_iter()
            .filter(|k| k.spec().own_header)
            .collect();
        assert_eq!(
            own_header,
            [
                AttributeKind::Blueprint,
                AttributeKind::Vocabulary,
                AttributeKind::Dictionary
            ]
        );
    }

    #[test]
    fn a_trailing_prose_is_the_about_of_what_is_described() {
        assert_eq!(AttributeKind::Field.prose(), Prose::About);
        assert_eq!(AttributeKind::Var.prose(), Prose::About);
        assert_eq!(AttributeKind::Element.prose(), Prose::About);
        assert_eq!(AttributeKind::Attribute.prose(), Prose::About);
        assert_eq!(AttributeKind::Constructor.prose(), Prose::About);
        assert_eq!(AttributeKind::Macro.prose(), Prose::Value);
        assert_eq!(AttributeKind::Meta.prose(), Prose::None);
    }

    #[test]
    fn a_ctmt_file_has_the_attributes_that_do_not_presume_elements() {
        let in_ctmt: Vec<AttributeKind> = AttributeKind::ALL
            .into_iter()
            .filter(|k| k.allowed_in(Host::Ctmt))
            .collect();
        assert_eq!(
            in_ctmt,
            [
                AttributeKind::Kind,
                AttributeKind::Id,
                AttributeKind::Version,
                AttributeKind::Meta,
                AttributeKind::Format,
                AttributeKind::Blueprint,
                AttributeKind::Macro,
                AttributeKind::Var,
                AttributeKind::Use,
                AttributeKind::Type,
            ]
        );
    }

    #[test]
    fn the_vault_file_has_what_a_file_says_about_itself_and_what_the_vault_declares() {
        let in_vault: Vec<AttributeKind> = AttributeKind::ALL
            .into_iter()
            .filter(|k| k.allowed_in(Host::Vault))
            .collect();
        // The registrations are the vault's too, through `REGISTRATION`; the headers of a
        // blueprint, a vocabulary or a dictionary are not, for `vault.ctmt` is none of those.
        assert_eq!(
            in_vault,
            [
                AttributeKind::Kind,
                AttributeKind::Id,
                AttributeKind::Version,
                AttributeKind::Meta,
                AttributeKind::Format,
                AttributeKind::Field,
                AttributeKind::Workspace,
                AttributeKind::Cache,
                AttributeKind::Migration,
                AttributeKind::Macro,
                AttributeKind::Var,
                AttributeKind::Use,
            ]
        );
    }

    #[test]
    fn a_document_has_everything_but_what_governs_the_whole_vault() {
        let not_in_tmt: Vec<AttributeKind> = AttributeKind::ALL
            .into_iter()
            .filter(|k| !k.allowed_in(Host::Tmt))
            .collect();
        assert_eq!(
            not_in_tmt,
            [
                AttributeKind::Workspace,
                AttributeKind::Cache,
                AttributeKind::Migration
            ]
        );
    }
}
