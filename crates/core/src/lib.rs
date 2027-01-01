// Naygo — núcleo: lógica pura de filesystem, sin UI ni Windows.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

//! `naygo-core` contiene toda la lógica testeable del explorador: modelo de
//! filesystem, motor de listado por streaming, ordenamiento y cancelación.
//! No depende de la UI ni de Windows.

pub mod archive_ops;
pub mod archive_tree;
pub mod basket;
pub mod batch_rename;
pub mod cancel;
pub mod changelog;
pub mod cli;
pub mod clipboard;
pub mod columns;
pub mod comparison_point;
pub mod config;
pub mod deep_listing;
pub mod delivery;
pub mod destination_radar;
pub mod disk;
pub mod dnd;
#[cfg(feature = "extensions")]
pub mod extension_wire;
#[cfg(feature = "extensions")]
pub mod extensions;
pub mod favorites;
pub mod filter;
pub mod footer;
pub mod format;
pub mod fs_model;
pub mod fs_util;
pub mod highlight;
pub mod i18n;
pub mod icon_kind;
pub mod icon_pack;
pub mod icon_set;
pub mod icon_source;
pub mod icons;
pub mod keymap;
pub mod listing;
pub mod listing_cache;
pub mod listing_changes;
pub mod listing_export;
pub mod listing_snapshot;
pub mod mesh_preview;
pub mod metadata;
pub mod naygolist;
pub mod new_file;
pub mod ops;
pub mod pack_error;
pub mod palette;
pub mod path_display;
pub mod path_identity;
pub mod path_input;
pub mod path_locality;
pub mod path_segments;
pub mod path_wire;
pub mod preview;
pub mod preview_animation_wire;
pub mod preview_policy;
pub mod preview_wire;
pub mod recent_dirs;
pub mod recipe;
pub mod recycle_index;
pub mod rename;
pub mod rename_trail;
pub mod render_hint;
pub mod saved_search;
pub mod search;
pub mod search_many;
pub mod sizing;
pub mod sort;
pub mod sync_plan;
pub mod task_space;
pub mod text_match;
pub mod text_transform;
pub mod theme;
pub mod toolbar_fit;
pub mod tree;
pub mod window_title;
pub mod workspace;

pub use cancel::CancellationToken;
pub use columns::{sort_key_of, ColumnKind, ColumnSpec, TableState};
pub use config::{BarPosition, OpsDisplay, OpsMode, Settings, WindowTitleMode};
pub use filter::{matches, ColumnFilter, VisibilityFlags};
pub use fs_model::{Entry, EntryKind, PaneState, SortKey, SortSpec, ViewMode};
pub use i18n::{pick_default_language, I18n, LangId};
pub use icon_kind::{category_for_extension, icon_key_for, DriveKind, FileCategory, IconKey};
pub use listing::{
    spawn_listing, spawn_listing_filtered, ListingFailure, ListingFilter, ListingMsg,
    ListingOutcome,
};
pub use ops::{
    ConflictAction, ConflictDecision, ConflictPolicy, OpKind, OpMsg, OpOutcome, OpPlan, OpProgress,
    OpRequest, OpStep, OpSummary,
};
pub use sort::sort_entries;
pub use theme::{Theme, ThemeBase, ThemeCatalog, ThemeColor, ThemeId};
pub use tree::{DirTree, NodeOutcome, NodeState, TreeNode};
pub use workspace::{
    FilePaneState, LayoutTemplate, NavHistory, PaneId, PaneNode, PanePurpose, TemplateStore,
    Workspace,
};
