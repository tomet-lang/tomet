//! What a [`Tome`] owns.

use tomet_ast::{Attribute, Document};

/// A vault's tree of parsed documents. Built by [`Tome::build`]; read through [`Tome::node`].
#[derive(Debug, Clone, PartialEq)]
pub struct Tome {
    pub vault: Vault,
}

/// The top of the tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Vault {
    /// The vault's own declarations, the header of its file (`vault.ctmt`): the vault's heading
    /// part. That file is data, so it adds no sections to the tree. A vault found with no such file
    /// has none.
    pub declarations: Vec<Attribute>,
    /// The vault's root directory, which is a [`Folder`] like any other.
    pub root: Folder,
}

/// A directory.
#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    /// The directory's own name. Empty for the vault's root, whose name is the vault's.
    pub name: String,
    /// The Folder's own node: the document in this directory with the vault's entry name. It is
    /// not one of the [`Folder::children`].
    pub entry: Option<NamedFile>,
    /// The directories and documents in this directory, in the order given to [`Tome::build`]'s
    /// collator. Names are unique here, and a directory appears only if a document is in it.
    pub children: Vec<Child>,
}

/// What a [`Folder`] holds besides its entry document.
#[derive(Debug, Clone, PartialEq)]
pub enum Child {
    Folder(Folder),
    Document(NamedFile),
}

impl Child {
    /// The name of the directory or file in its Folder.
    pub fn name(&self) -> &str {
        match self {
            Child::Folder(folder) => &folder.name,
            Child::Document(document) => &document.name,
        }
    }
}

/// A parsed [`Document`] and the name of the file it was read from: what a [`crate::Node::Document`] stands for,
/// and what a Folder's entry is.
#[derive(Debug, Clone, PartialEq)]
pub struct NamedFile {
    /// The file name, without its directory.
    pub name: String,
    pub file: Document,
}
