//! The item table: what an item is, and the file it is written in.

use std::collections::{
    BTreeMap,
    BTreeSet,
};

use serde::{
    Deserialize,
    Serialize,
};

use crate::shape::Shape;

/// The most items one [`Catalog`] holds: one per [`ItemId`].
pub const MAX_CATALOG_ITEMS: usize = u16::MAX as usize + 1;

/// The most distinct tags one [`Catalog`] holds: one per [`Tag`]. Items sharing
/// a tag count it once.
pub const MAX_CATALOG_TAGS: usize = u16::MAX as usize + 1;

/// A word an item carries and a grid can be built to accept — `helmet`,
/// `optic`, `medical`.
///
/// The number is an index into the [`Catalog`]'s tag table, not a hash: two
/// catalogues number their tags differently, so a `Tag` is only meaningful
/// beside the catalogue it came from. [`Catalog::tag`] is how a caller gets one
/// from the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Tag(pub u16);

/// An item's index in the [`Catalog`], in the order the file lists them.
///
/// This is a position and nothing more, so it moves when the file is edited.
/// [`Catalog::key`] is the id a save writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ItemId(pub u16);

/// Everything one kind of item is.
///
/// Definitions are immutable and shared: a hundred bandages are one `ItemDef`
/// and a hundred [`Stack`](crate::Stack)s pointing at it.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemDef {
    name: String,
    shape: Shape,
    tags: Vec<Tag>,
    stack_max: u16,
    weight_g: u32,
    letter: char,
    colour: [f32; 4],
}

impl ItemDef {
    /// The name the file gives it, which is also what [`Catalog::key`] hashes.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The footprint at [`Rotation::Deg0`](crate::Rotation::Deg0).
    #[must_use]
    pub const fn shape(&self) -> Shape {
        self.shape
    }

    /// The tags it carries, in file order.
    #[must_use]
    pub fn tags(&self) -> &[Tag] {
        &self.tags
    }

    /// Whether it carries `tag`, which is what a filtered grid asks.
    #[must_use]
    pub fn has_tag(&self, tag: Tag) -> bool {
        self.tags.contains(&tag)
    }

    /// The most of it one stack holds. `1` means it does not stack.
    #[must_use]
    pub const fn stack_max(&self) -> u16 {
        self.stack_max
    }

    /// What one of it weighs, in grams.
    #[must_use]
    pub const fn weight_g(&self) -> u32 {
        self.weight_g
    }

    /// The character a panel draws in its cells until there is an icon.
    ///
    /// This and [`colour`](Self::colour) are the placeholder cell, and they are
    /// in the definition rather than in a game's own table because the
    /// catalogue is the one file that already names every item. `crcbl icon
    /// bake` is what replaces them; `docs/plan/inventory.md` has that.
    #[must_use]
    pub const fn letter(&self) -> char {
        self.letter
    }

    /// The linear RGBA the placeholder cell is drawn in.
    #[must_use]
    pub const fn colour(&self) -> [f32; 4] {
        self.colour
    }
}

/// Every item a session knows about, plus the tag vocabulary they use.
///
/// Built from one RON document and then read-only. Lookups are linear scans in
/// file order — there is no `HashMap` in this crate, for the reason the crate
/// docs give, and a catalogue is tens of entries rather than thousands.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "CatalogFile", into = "CatalogFile")]
pub struct Catalog {
    items: Vec<ItemDef>,
    tags: Vec<String>,
}

impl Catalog {
    /// Parses one RON document.
    ///
    /// # Errors
    ///
    /// [`CatalogError::Parse`] if the text is not RON, or is RON that is not a
    /// catalogue: an unknown field, a footprint past [`MAX_SHAPE`](crate::MAX_SHAPE),
    /// a missing bracket. It names the line and the column ron stopped at and
    /// carries ron's own message, which is what holds the offending field's
    /// name.
    ///
    /// [`CatalogError::TooManyItems`] past [`MAX_CATALOG_ITEMS`] items, and
    /// [`CatalogError::TooManyTags`] past [`MAX_CATALOG_TAGS`] distinct tags.
    pub fn from_ron(text: &str) -> Result<Self, CatalogError> {
        let file: CatalogFile = ron::from_str(text).map_err(CatalogError::from_spanned)?;
        Self::try_from(file)
    }

    /// Writes the catalogue back out, deterministically.
    ///
    /// **Byte-identical for equal catalogues, on every platform.** Items print
    /// in the order they are held, fields in struct order, and the newline is
    /// pinned to `\n` rather than left to [`ron::ser::PrettyConfig`]'s default
    /// of `\r\n` on Windows.
    ///
    /// # Panics
    ///
    /// Never, in practice: a catalogue is strings, integers, floats and
    /// sequences, and ron's serializer has no failing path over those. The
    /// `Result` it returns exists for maps with non-string keys and for
    /// `Serialize` implementations that raise their own errors, and a catalogue
    /// has neither.
    #[must_use]
    pub fn to_ron(&self) -> String {
        ron::ser::to_string_pretty(self, Self::pretty())
            .expect("a Catalog has no serializer path that can fail")
    }

    /// The one writer configuration, so nothing that later writes a catalogue
    /// can disagree with [`to_ron`](Self::to_ron) about what a file looks like.
    fn pretty() -> ron::ser::PrettyConfig {
        ron::ser::PrettyConfig::new()
            .new_line("\n")
            .indentor("    ")
            .struct_names(true)
    }

    /// The definition at `id`, or `None` if the id is not this catalogue's.
    #[must_use]
    pub fn get(&self, id: ItemId) -> Option<&ItemDef> {
        self.items.get(id.0 as usize)
    }

    /// The id of the first item named `name`.
    ///
    /// Names are not checked for uniqueness — a catalogue with two `bandage`
    /// entries parses, and this finds the first.
    #[must_use]
    pub fn id_of(&self, name: &str) -> Option<ItemId> {
        self.items
            .iter()
            .position(|item| item.name == name)
            .and_then(|index| u16::try_from(index).ok())
            .map(ItemId)
    }

    /// The tag named `name`, if any item in this catalogue carries it.
    #[must_use]
    pub fn tag(&self, name: &str) -> Option<Tag> {
        self.tags
            .iter()
            .position(|tag| tag == name)
            .and_then(|index| u16::try_from(index).ok())
            .map(Tag)
    }

    /// The tag's name, which is what a refusal is reported to a player as.
    #[must_use]
    pub fn tag_name(&self, tag: Tag) -> Option<&str> {
        self.tags.get(tag.0 as usize).map(String::as_str)
    }

    /// The stable id of `id`: the FNV-1a hash of its name.
    ///
    /// [`ItemId`] is a position and moves when the file is edited, so a save
    /// writes this instead and reads it back through [`by_key`](Self::by_key).
    /// FNV-1a ([`crcbl_core::hash`]) because it is defined over bytes rather
    /// than over a `Hasher` whose output Rust does not promise across releases,
    /// and because a collision costs an item, not a security property.
    #[must_use]
    pub fn key(&self, id: ItemId) -> Option<u32> {
        self.get(id)
            .map(|item| crcbl_core::hash::fnv1a_32(item.name.as_bytes()))
    }

    /// The item whose [`key`](Self::key) is `key`.
    #[must_use]
    pub fn by_key(&self, key: u32) -> Option<ItemId> {
        self.items
            .iter()
            .position(|item| crcbl_core::hash::fnv1a_32(item.name.as_bytes()) == key)
            .and_then(|index| u16::try_from(index).ok())
            .map(ItemId)
    }

    /// Every definition, in file order.
    pub fn items(&self) -> impl Iterator<Item = (ItemId, &ItemDef)> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| Some((ItemId(u16::try_from(index).ok()?), item)))
    }

    /// How many items the catalogue holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the catalogue holds nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// What a catalogue looks like on disk, which is deliberately not what it looks
/// like in memory.
///
/// The one difference is tags: a file writes them as the words a person typed
/// and this interns them into the table [`Tag`] indexes, in first-appearance
/// order over items in file order. That order is a function of the file alone,
/// so a catalogue written back out reproduces the file it was read from, and a
/// hand-written data file never spells a tag as a number.
#[derive(Serialize, Deserialize)]
#[serde(rename = "Catalog", deny_unknown_fields)]
struct CatalogFile {
    items: Vec<ItemFile>,
}

/// One item's line in the file. See [`CatalogFile`].
#[derive(Serialize, Deserialize)]
#[serde(rename = "Item", deny_unknown_fields)]
struct ItemFile {
    name: String,
    shape: Shape,
    /// Omitted rather than written as `[]` is accepted on the way in; the
    /// writer always spells it, so a file it produced round-trips exactly.
    #[serde(default)]
    tags: Vec<String>,
    stack_max: u16,
    weight_g: u32,
    letter: char,
    colour: [f32; 4],
}

impl TryFrom<CatalogFile> for Catalog {
    type Error = CatalogError;

    fn try_from(file: CatalogFile) -> Result<Self, CatalogError> {
        if file.items.len() > MAX_CATALOG_ITEMS {
            return Err(CatalogError::TooManyItems {
                count: file.items.len(),
            });
        }
        let distinct = file
            .items
            .iter()
            .flat_map(|item| &item.tags)
            .collect::<BTreeSet<_>>()
            .len();
        if distinct > MAX_CATALOG_TAGS {
            return Err(CatalogError::TooManyTags { count: distinct });
        }

        let mut tags: Vec<String> = Vec::new();
        let mut interned: BTreeMap<String, Tag> = BTreeMap::new();
        let items = file
            .items
            .into_iter()
            .map(|item| ItemDef {
                name: item.name,
                shape: item.shape,
                tags: item
                    .tags
                    .into_iter()
                    .map(|name| {
                        *interned.entry(name).or_insert_with_key(|name| {
                            let index = u16::try_from(tags.len())
                                .expect("the distinct tags were counted above");
                            tags.push(name.clone());
                            Tag(index)
                        })
                    })
                    .collect(),
                stack_max: item.stack_max,
                weight_g: item.weight_g,
                letter: item.letter,
                colour: item.colour,
            })
            .collect();
        Ok(Self { items, tags })
    }
}

impl From<Catalog> for CatalogFile {
    fn from(catalog: Catalog) -> Self {
        let names = catalog.tags;
        Self {
            items: catalog
                .items
                .into_iter()
                .map(|item| ItemFile {
                    name: item.name,
                    shape: item.shape,
                    tags: item
                        .tags
                        .into_iter()
                        .map(|tag| names.get(tag.0 as usize).cloned().unwrap_or_default())
                        .collect(),
                    stack_max: item.stack_max,
                    weight_g: item.weight_g,
                    letter: item.letter,
                    colour: item.colour,
                })
                .collect(),
        }
    }
}

/// Why a string is not a [`Catalog`].
#[derive(Clone, Debug, PartialEq, Eq, crcbl_error::Error)]
pub enum CatalogError {
    /// The text is not a catalogue.
    ///
    /// ron's own [`SpannedError`](ron::error::SpannedError) reduced to the
    /// three things a person fixing the file needs, so a caller reporting it
    /// does not have to depend on ron's types. This is the shape
    /// `crcbl_render::stack::StackError` already has, and for the same reason.
    #[error("line {line}, column {column}: {message}")]
    Parse {
        /// Where the parser was when it gave up: the **start** of the span,
        /// which for an unknown field is the field's own name rather than the
        /// end of the document.
        line: usize,
        /// The column of `line`, 1-based as ron counts it.
        column: usize,
        /// What ron said, without the position it says it at.
        message: String,
    },
    /// More items than an [`ItemId`] can name.
    #[error("{count} items is past the {MAX_CATALOG_ITEMS} a catalogue can name")]
    TooManyItems {
        /// How many the file lists.
        count: usize,
    },
    /// More distinct tags than a [`Tag`] can name.
    #[error("{count} distinct tags is past the {MAX_CATALOG_TAGS} a catalogue can name")]
    TooManyTags {
        /// How many distinct tags the file's items carry.
        count: usize,
    },
}

impl CatalogError {
    fn from_spanned(error: ron::error::SpannedError) -> Self {
        Self::Parse {
            line: error.span.start.line,
            column: error.span.start.col,
            message: error.code.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use super::*;

    /// A catalogue in the shape `to_ron` writes: struct names on, four-space
    /// indent, every field spelled, a trailing comma on every entry.
    const CANONICAL: &str = r###"Catalog(
    items: [
        Item(
            name: "bandage",
            shape: [
                "#",
            ],
            tags: [
                "medical",
            ],
            stack_max: 5,
            weight_g: 30,
            letter: 'b',
            colour: (0.9, 0.2, 0.2, 1.0),
        ),
        Item(
            name: "helmet",
            shape: [
                "##",
                "##",
            ],
            tags: [
                "helmet",
            ],
            stack_max: 1,
            weight_g: 1200,
            letter: 'h',
            colour: (0.3, 0.4, 0.5, 1.0),
        ),
    ],
)"###;

    /// **A catalogue written out reads back the same, byte for byte.** The
    /// round trip is asserted on the *text* rather than on the parsed value,
    /// because a writer that reordered fields, printed `2` for a float, or
    /// emitted `\r\n` would still compare equal after a second parse — and the
    /// thing a data file in git needs is that the bytes do not move.
    ///
    /// The second half asserts the parsed value too, so a writer that agreed
    /// with itself while dropping a field cannot pass on the text alone.
    #[test]
    fn a_catalogue_written_out_reads_back_the_same() {
        let catalog = Catalog::from_ron(CANONICAL).expect("the canonical file parses");
        assert_eq!(catalog.to_ron(), CANONICAL, "the writer is not the file");
        assert_eq!(
            Catalog::from_ron(&catalog.to_ron()).expect("what to_ron wrote has to parse"),
            catalog,
        );
        assert!(!catalog.to_ron().contains('\r'), "the newline is pinned");

        assert_eq!(catalog.len(), 2);
        assert!(!catalog.is_empty());
        let bandage = catalog.id_of("bandage").expect("it is in the file");
        let helmet = catalog.id_of("helmet").expect("it is in the file");
        assert_eq!(bandage, ItemId(0), "file order is id order");
        assert_eq!(helmet, ItemId(1));
        assert_eq!(catalog.id_of("nothing"), None);

        let def = catalog
            .get(bandage)
            .expect("the id came from this catalogue");
        assert_eq!(def.name(), "bandage");
        assert_eq!(def.stack_max(), 5);
        assert_eq!(def.weight_g(), 30);
        assert_eq!(def.letter(), 'b');
        assert_eq!(def.colour(), [0.9, 0.2, 0.2, 1.0]);
        assert_eq!(def.shape().width(), 1);
        assert_eq!(def.shape().height(), 1);

        let medical = catalog.tag("medical").expect("the bandage carries it");
        assert_eq!(
            medical,
            Tag(0),
            "first appearance in file order is tag order"
        );
        assert_eq!(catalog.tag("helmet"), Some(Tag(1)));
        assert_eq!(catalog.tag("optic"), None, "no item carries it");
        assert_eq!(catalog.tag_name(medical), Some("medical"));
        assert!(def.has_tag(medical));
        assert_eq!(def.tags(), &[medical]);
        assert!(!def.has_tag(Tag(1)));
    }

    /// **The save's item id survives an edit to the file that the position
    /// does not.** Inserting an item ahead of `helmet` moves its [`ItemId`] and
    /// must not move its [`Catalog::key`], which is the whole reason a second
    /// id exists.
    #[test]
    fn the_stable_key_outlives_a_catalogue_edit() {
        let catalog = Catalog::from_ron(CANONICAL).expect("the canonical file parses");
        let helmet = catalog.id_of("helmet").expect("it is in the file");
        let key = catalog.key(helmet).expect("the id is this catalogue's");

        let edited = Catalog::from_ron(&CANONICAL.replace(
            "        Item(\n            name: \"bandage\",",
            "        Item(\n            name: \"splint\",\n            shape: [\n                \"#\",\n            ],\n            tags: [],\n            stack_max: 1,\n            weight_g: 90,\n            letter: 's',\n            colour: (1.0, 1.0, 1.0, 1.0),\n        ),\n        Item(\n            name: \"bandage\",",
        ))
        .expect("the edited file parses");
        let moved = edited.id_of("helmet").expect("it is still in the file");
        assert_ne!(moved, helmet, "the edit moved its position");
        assert_eq!(edited.key(moved), Some(key), "the key is not its position");
        assert_eq!(edited.by_key(key), Some(moved));
        assert_eq!(edited.by_key(key.wrapping_add(1)), None);

        assert_eq!(key, 0x8d7a_7c20, "saves hold FNV-1a of the name");
    }

    /// **A file this build cannot stand behind is refused with a position.** A
    /// caller shows the player which line to fix, so the line and the column
    /// have to be ron's and not zero.
    #[test]
    fn a_catalogue_that_is_not_one_is_refused_where_it_went_wrong() {
        assert!(Catalog::from_ron("not ron").is_err());

        let unknown = Catalog::from_ron(&CANONICAL.replace("stack_max: 5", "stackmax: 5"))
            .expect_err("an unknown field is not a catalogue");
        let shown = unknown.to_string();
        let CatalogError::Parse {
            line,
            column,
            message,
        } = unknown
        else {
            panic!("an unknown field is a parse error: {shown}");
        };
        assert!(line > 1, "the position is ron's, not zero");
        assert!(column >= 1);
        assert!(
            message.contains("stackmax"),
            "ron's message names the field: {message}"
        );
        assert!(
            shown.starts_with(&format!("line {line}, column ")),
            "{shown}"
        );

        let huge = Catalog::from_ron(&CANONICAL.replace("\"#\",", "\"#########\","))
            .expect_err("a footprint past the mask is not a catalogue");
        assert!(
            huge.to_string().contains("footprint"),
            "the shape's own refusal is what ron reports: {huge}"
        );
    }

    /// A catalogue file of one item per entry of `items`, each named and tagged
    /// as its entry says.
    fn file_of(items: impl Iterator<Item = (String, Vec<String>)>) -> String {
        let mut text = String::from("Catalog(items: [");
        for (name, tags) in items {
            write!(
                text,
                "Item(name: {name:?}, shape: [\"#\"], tags: {tags:?}, stack_max: 1, \
                 weight_g: 1, letter: 'i', colour: (1.0, 1.0, 1.0, 1.0)),"
            )
            .expect("writing into a String cannot fail");
        }
        text.push_str("])");
        text
    }

    /// `count` items with distinct names and no tags.
    fn items_file(count: usize) -> String {
        file_of((0..count).map(|n| (format!("i{n}"), Vec::new())))
    }

    /// `count` distinct tags, spread over items of a few hundred each.
    fn tags_file(count: usize) -> String {
        let names: Vec<String> = (0..count).map(|n| format!("t{n}")).collect();
        file_of(
            names
                .chunks(256)
                .enumerate()
                .map(|(n, tags)| (format!("i{n}"), tags.to_vec())),
        )
    }

    #[test]
    fn a_catalogue_of_as_many_items_as_ids_can_name_is_kept_whole() {
        let catalog = Catalog::from_ron(&items_file(MAX_CATALOG_ITEMS)).expect("at the limit");
        assert_eq!(catalog.len(), MAX_CATALOG_ITEMS);
        assert_eq!(catalog.items().count(), MAX_CATALOG_ITEMS);
        let last = format!("i{}", MAX_CATALOG_ITEMS - 1);
        assert_eq!(catalog.id_of(&last), Some(ItemId(u16::MAX)));
        assert_eq!(Catalog::from_ron(&catalog.to_ron()), Ok(catalog));
    }

    #[test]
    fn a_catalogue_with_one_item_too_many_is_refused() {
        let text = items_file(MAX_CATALOG_ITEMS + 1);
        let refusal = Catalog::from_ron(&text).map(|catalog| catalog.len());
        assert_eq!(
            refusal,
            Err(CatalogError::TooManyItems {
                count: MAX_CATALOG_ITEMS + 1
            })
        );
        assert_eq!(
            refusal.map_err(|why| why.to_string()),
            Err("65537 items is past the 65536 a catalogue can name".to_owned())
        );
        assert!(
            ron::from_str::<Catalog>(&text).is_err(),
            "deserializing refuses it too"
        );
    }

    #[test]
    fn as_many_distinct_tags_as_ids_can_name_are_kept_whole() {
        let catalog = Catalog::from_ron(&tags_file(MAX_CATALOG_TAGS)).expect("at the limit");
        let last = format!("t{}", MAX_CATALOG_TAGS - 1);
        assert_eq!(catalog.tag(&last), Some(Tag(u16::MAX)));
        assert_eq!(catalog.tag_name(Tag(u16::MAX)), Some(last.as_str()));
        assert_eq!(Catalog::from_ron(&catalog.to_ron()), Ok(catalog));
    }

    #[test]
    fn one_distinct_tag_too_many_is_refused() {
        let text = tags_file(MAX_CATALOG_TAGS + 1);
        let refusal = Catalog::from_ron(&text).map(|catalog| catalog.len());
        assert_eq!(
            refusal,
            Err(CatalogError::TooManyTags {
                count: MAX_CATALOG_TAGS + 1
            })
        );
        assert_eq!(
            refusal.map_err(|why| why.to_string()),
            Err("65537 distinct tags is past the 65536 a catalogue can name".to_owned())
        );
        assert!(
            ron::from_str::<Catalog>(&text).is_err(),
            "deserializing refuses it too"
        );
    }

    #[test]
    fn the_tag_limit_counts_distinct_tags_and_not_occurrences() {
        let tags = ["a".to_owned(), "b".to_owned()];
        let per_item = MAX_CATALOG_TAGS / 256 + 1;
        let repeated: Vec<String> = tags.iter().cycle().take(per_item).cloned().collect();
        let text = file_of((0..256).map(|n| (format!("i{n}"), repeated.clone())));
        let catalog = Catalog::from_ron(&text).expect("two distinct tags");
        let occurrences: usize = catalog.items().map(|(_, item)| item.tags().len()).sum();
        assert!(occurrences > MAX_CATALOG_TAGS);
        assert_eq!(catalog.tag("a"), Some(Tag(0)));
        assert_eq!(catalog.tag("b"), Some(Tag(1)));
        assert_eq!(catalog.tag_name(Tag(2)), None);
    }

    #[test]
    fn a_duplicate_name_finds_the_first_item_of_that_name() {
        let text = file_of(
            ["a", "b", "a"]
                .into_iter()
                .map(|n| (n.to_owned(), Vec::new())),
        );
        let catalog = Catalog::from_ron(&text).expect("duplicate names are valid");
        assert_eq!(catalog.len(), 3);
        assert_eq!(catalog.id_of("a"), Some(ItemId(0)));
        let key = catalog.key(ItemId(2)).expect("the third item is there");
        assert_eq!(catalog.by_key(key), Some(ItemId(0)));
    }
}
