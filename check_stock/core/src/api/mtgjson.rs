//! MTGJSON client and precon decklist types — shared implementation lives in
//! `mtg_common`.
//!
//! Client methods return `MtgError`, which converts into this crate's
//! `ApiError` via `From` at call sites.

pub use mtg_common::mtgjson::{
    is_safe_deck_file_name, is_safe_set_code, resolve_decks, set_file_name, BoosterConfig,
    BoosterSheet, BoosterVariant, CatalogProduct, CatalogSet, DeckBoard, DeckCard, DeckKey,
    DeckListEntry, DeckRef, DeckResolution, FixedCard, MtgjsonClient, PackRef, PreconDeck,
    SealedCatalog, SealedContents, SealedIndex, SealedKind, SealedPrecon, SetCard, SetData,
};
