// Naygo — puente i18n: vuelca los textos del idioma activo al global `Tr` de Slint. Una sola
// función (apply) mantiene sincronizados los catálogos (es.json/en.json) con las propiedades
// del global. Se llama al arrancar y cada vez que cambia el idioma.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT

use crate::config_ctrl::ConfigCtrl;
use crate::{TextUtil, Tr};
use slint::{ComponentHandle, Global};

/// Aplica todos los textos del idioma activo al global `Tr` de la ventana `ui`.
///
/// Genérico sobre la ventana: cada ventana Slint (AppWindow, ConfigWindow) tiene su PROPIA
/// copia del global `Tr`, así que hay que aplicarlo a cada instancia por separado.
pub fn apply<'a, W>(ui: &'a W, c: &ConfigCtrl)
where
    W: ComponentHandle,
    Tr<'a>: Global<'a, W>,
    TextUtil<'a>: Global<'a, W>,
{
    use naygo_core::{
        keymap::Action,
        text_match::{contains_folded, fold_for_match},
    };
    // Respaldo del `contains` que Slint no expone, para el buscador de Configuración: sin distinguir
    // mayúsculas ni tildes. Se (re)liga en cada apply.
    ui.global::<TextUtil>()
        .on_contains(|haystack, needle| contains_folded(&haystack, &fold_for_match(needle.trim())));
    let tr = ui.global::<Tr>();
    tr.set_fonts_title(c.t("fonts.title").into());
    tr.set_fonts_help(c.t("fonts.help").into());
    tr.set_fonts_interface(c.t("fonts.interface").into());
    tr.set_fonts_listings(c.t("fonts.listings").into());
    tr.set_fonts_preview(c.t("fonts.preview").into());
    tr.set_fonts_system(c.t("fonts.system").into());
    tr.set_fonts_inherit(c.t("fonts.inherit").into());
    tr.set_refresh_panel(c.t("refresh.panel").into());
    tr.set_refresh_all(c.t("refresh.all").into());
    tr.set_spaces_recents(c.t("spaces.recents").into());
    tr.set_retry_title(c.t("retry.title").into());
    tr.set_retry_filter(c.t("retry.filter").into());
    tr.set_retry_review(c.t("retry.review").into());
    tr.set_retry_help(c.t("retry.help").into());
    tr.set_retry_changed(c.t("retry.changed").into());
    tr.set_retry_invalid(c.t("retry.invalid").into());
    tr.set_points_title(c.t("points.title").into());
    tr.set_points_help(c.t("points.help").into());
    tr.set_points_root(c.t("points.root").into());
    tr.set_points_recursive(c.t("points.recursive").into());
    tr.set_points_hashed(c.t("points.hashed").into());
    tr.set_points_exclusions(c.t("points.exclusions").into());
    tr.set_points_new(c.t("points.new").into());
    tr.set_points_capture(c.t("points.capture").into());
    tr.set_points_open(c.t("points.open").into());
    tr.set_points_compare(c.t("points.compare").into());
    tr.set_points_export(c.t("points.export").into());
    tr.set_points_delete(c.t("points.delete").into());
    tr.set_points_delete_confirm(c.t("points.delete_confirm").into());
    tr.set_points_basket(c.t("points.basket").into());
    tr.set_points_basket_help(c.t("points.basket_help").into());
    tr.set_points_captured(c.t("points.captured").into());
    tr.set_points_entries(c.t("points.entries").into());
    tr.set_points_complete(c.t("points.complete").into());
    tr.set_points_partial(c.t("points.partial").into());
    tr.set_points_rows_limit(c.t("points.rows_limit").into());
    tr.set_points_added(c.t("points.added").into());
    tr.set_points_modified(c.t("points.modified").into());
    tr.set_points_missing(c.t("points.missing").into());
    tr.set_points_unknown(c.t("points.unknown").into());
    tr.set_points_same_metadata(c.t("points.same_metadata").into());
    tr.set_points_same_content(c.t("points.same_content").into());
    tr.set_points_version(c.t("points.version").into());
    tr.set_points_limit(c.t("points.limit").into());
    tr.set_points_changed(c.t("points.changed").into());
    tr.set_points_invalid(c.t("points.invalid").into());
    tr.set_points_exported(c.t("points.exported").into());
    tr.set_points_recycled(c.t("points.recycled").into());
    tr.set_edit_path(c.t("action.edit_path").into());
    // Tooltip de un botón de la toolbar CON atajo: concatena el texto base i18n con el atajo REAL
    // configurado en el keymap (formato legible, p. ej. "Atrás (Alt+←)"). Si el usuario cambió el
    // atajo en Config → Atajos, el tooltip lo refleja en caliente; si la acción quedó sin atajo,
    // muestra solo el texto base. Centralizar acá evita hardcodear el atajo en cada idioma.
    let tip = |key: &str, action: Action| -> slint::SharedString {
        let base = c.t(key);
        let chord = c.chord_text_for(action);
        if chord.is_empty() {
            base.into()
        } else {
            format!("{base} ({chord})").into()
        }
    };
    // Encabezado de panel: maximizar muestra el atajo real de ToggleMaximizePane.
    tr.set_pane_maximize(tip("action.maximize_pane", Action::ToggleMaximizePane));
    // Barra de herramientas.
    tr.set_edit_path_tip(tip("action.edit_path", Action::EditPath));
    tr.set_toolbar_up(c.t("slint.toolbar.up").into());
    tr.set_toolbar_up_tip(tip("toolbar.up", Action::GoUp));
    tr.set_nav_back_tip(tip("slint.toolbar.back_tip", Action::GoBack));
    tr.set_nav_forward_tip(tip("slint.toolbar.forward_tip", Action::GoForward));
    tr.set_nav_home_tip(tip("slint.toolbar.home_tip", Action::GoHome));
    tr.set_nav_back_history_tip(c.t("slint.toolbar.back_history").into());
    tr.set_nav_forward_history_tip(c.t("slint.toolbar.forward_history").into());
    tr.set_toolbar_add_tip(tip("slint.toolbar.add", Action::SplitPanel));
    tr.set_toolbar_panel(c.t("slint.toolbar.panel").into());
    tr.set_toolbar_panel_tip(c.t("toolbar.add_other").into());
    tr.set_toolbar_swap(c.t("slint.toolbar.swap").into());
    tr.set_toolbar_swap_tip(c.t("toolbar.swap_panes").into());
    tr.set_toolbar_clone(c.t("slint.toolbar.clone").into());
    tr.set_toolbar_clone_tip(c.t("toolbar.clone_path").into());
    tr.set_toolbar_tabs(c.t("slint.toolbar.tabs").into());
    tr.set_toolbar_tabs_tip(c.t("slint.toolbar.tabs_tip").into());
    tr.set_pathbar_fav_tip(c.t("slint.pathbar.fav_tip").into());
    tr.set_pathbar_copy_tip(c.t("slint.pathbar.copy_tip").into());
    tr.set_pathbar_shell_menu_tip(c.t("slint.pathbar.shell_menu_tip").into());
    tr.set_pathbar_copied(c.t("slint.pathbar.copied").into());
    tr.set_copied_clipboard(c.t("slint.copied_clipboard").into());
    tr.set_pathbar_ancestors_tip(c.t("slint.pathbar.ancestors_tip").into());
    tr.set_pathbar_more_tip(c.t("slint.pathbar.more_tip").into());
    tr.set_drive_eject_tip(c.t("slint.drive.eject_tip").into());
    tr.set_drive_eject(c.t("slint.drive.eject").into());
    tr.set_drive_more(c.t("slint.drive.more").into());
    tr.set_drive_all(c.t("slint.drive.all").into());
    tr.set_drive_eject_ok(c.t("slint.drive.eject_ok").into());
    tr.set_drive_eject_in_use(c.t("slint.drive.eject_in_use").into());
    tr.set_drive_eject_failed(c.t("slint.drive.eject_failed").into());
    tr.set_drive_eject_confirm_title(c.t("slint.drive.eject_confirm_title").into());
    tr.set_drive_eject_confirm(c.t("slint.drive.eject_confirm").into());
    tr.set_drive_eject_with_panes(c.t("drive.eject_with_panes").into());
    tr.set_drive_eject_anyway(c.t("drive.eject_anyway").into());
    tr.set_drive_eject_in_use_external(c.t("drive.eject_in_use_external").into());
    tr.set_toolbar_config_tip(tip("slint.toolbar.config_tip", Action::OpenConfig));
    tr.set_toolbar_layouts(c.t("slint.toolbar.layouts").into());
    tr.set_toolbar_layouts_tip(tip("slint.toolbar.layouts_tip", Action::LayoutsMenu));
    tr.set_toolbar_new_folder(c.t("slint.toolbar.new_folder").into());
    tr.set_toolbar_new_folder_tip(tip("slint.toolbar.new_folder_tip", Action::NewDir));
    tr.set_toolbar_terminal(c.t("slint.toolbar.terminal").into());
    tr.set_toolbar_terminal_tip(tip("slint.toolbar.terminal_tip", Action::OpenTerminal));
    tr.set_toolbar_terminal_wsl(c.t("slint.toolbar.terminal_wsl").into());
    tr.set_layout_save_current(c.t("slint.layout.save_current").into());
    tr.set_layout_save_title(c.t("slint.layout.save_title").into());
    tr.set_layout_save_placeholder(c.t("slint.layout.save_placeholder").into());
    tr.set_layout_save_non_utf8_path(c.t("slint.layout.save_non_utf8_path").into());
    // Menú desplegable "agregar panel".
    tr.set_add_files(c.t("slint.add.files").into());
    tr.set_add_tree(c.t("pane.tree.title").into());
    tr.set_add_inspector(c.t("pane.inspector.title").into());
    tr.set_add_history(c.t("pane.history.title").into());
    tr.set_add_favorites(c.t("pane.favorites.title").into());
    tr.set_add_preview(c.t("pane.preview.title").into());
    tr.set_add_operations(c.t("ops.menu_label").into());
    tr.set_add_basket(c.t("basket.title").into());
    tr.set_add_search(c.t("pane.search.title").into());
    tr.set_add_linked_browser(c.t("slint.add.linked_browser").into());
    tr.set_tree_link_tip(c.t("tree.link.tip").into());
    tr.set_basket_title(c.t("basket.title").into());
    tr.set_basket_empty(c.t("basket.empty").into());
    tr.set_basket_copy(c.t("basket.copy").into());
    tr.set_basket_move(c.t("basket.move").into());
    tr.set_basket_delete(c.t("basket.delete").into());
    tr.set_basket_scope(c.t("basket.scope").into());
    tr.set_delivery_title(c.t("delivery.title").into());
    tr.set_spaces_title(c.t("spaces.title").into());
    tr.set_queries_title(c.t("queries.title").into());
    tr.set_queries_help(c.t("queries.help").into());
    tr.set_queries_name(c.t("queries.name").into());
    tr.set_queries_roots_help(c.t("queries.roots_help").into());
    tr.set_queries_min(c.t("queries.min").into());
    tr.set_queries_max(c.t("queries.max").into());
    tr.set_queries_date(c.t("queries.date").into());
    tr.set_queries_any(c.t("queries.any").into());
    tr.set_queries_today(c.t("queries.today").into());
    tr.set_queries_week(c.t("queries.week").into());
    tr.set_queries_days7(c.t("queries.days7").into());
    tr.set_queries_days30(c.t("queries.days30").into());
    tr.set_queries_month(c.t("queries.month").into());
    tr.set_recipes_title(c.t("recipes.title").into());
    tr.set_recipes_help(c.t("recipes.help").into());
    tr.set_recipes_name(c.t("recipes.name").into());
    tr.set_recipes_default_name(c.t("recipes.default_name").into());
    tr.set_recipes_open(c.t("recipes.open").into());
    tr.set_recipes_gather(c.t("recipes.gather").into());
    tr.set_recipes_selection(c.t("recipes.selection").into());
    tr.set_recipes_query(c.t("recipes.query").into());
    tr.set_recipes_import_query(c.t("recipes.import_query").into());
    tr.set_recipes_roots(c.t("recipes.roots").into());
    tr.set_recipes_filter(c.t("recipes.filter").into());
    tr.set_recipes_pattern(c.t("recipes.pattern").into());
    tr.set_recipes_content(c.t("recipes.content").into());
    tr.set_recipes_case(c.t("recipes.case").into());
    tr.set_recipes_wildcards(c.t("recipes.wildcards").into());
    tr.set_recipes_output(c.t("recipes.output").into());
    tr.set_recipes_destination_help(c.t("recipes.destination_help").into());
    tr.set_recipes_destination(c.t("recipes.destination").into());
    tr.set_recipes_prepare(c.t("recipes.prepare").into());
    tr.set_recipes_run(c.t("recipes.run").into());
    tr.set_recipes_loaded(c.t("recipes.loaded").into());
    tr.set_recipes_steps(c.t("recipes.steps").into());
    tr.set_recipes_examined(c.t("recipes.examined").into());
    tr.set_recipes_matched(c.t("recipes.matched").into());
    tr.set_recipes_rows_limit(c.t("recipes.rows_limit").into());
    tr.set_recipes_partial(c.t("recipes.partial").into());
    tr.set_recipes_empty(c.t("recipes.empty").into());
    tr.set_recipes_files_only(c.t("recipes.files_only").into());
    tr.set_recipes_version(c.t("recipes.version").into());
    tr.set_recipes_invalid(c.t("recipes.invalid").into());
    tr.set_queries_load(c.t("queries.load").into());
    tr.set_queries_forget(c.t("queries.forget").into());
    tr.set_queries_basket(c.t("queries.basket").into());
    tr.set_spaces_help(c.t("spaces.help").into());
    tr.set_spaces_root_help(c.t("spaces.root_help").into());
    tr.set_spaces_favorites_scope(c.t("spaces.favorites_scope").into());
    tr.set_spaces_favorites_global(c.t("spaces.favorites_global").into());
    tr.set_spaces_favorites_private(c.t("spaces.favorites_private").into());
    tr.set_spaces_root(c.t("spaces.root").into());
    tr.set_spaces_working(c.t("spaces.working").into());
    tr.set_spaces_save_as(c.t("spaces.save_as").into());
    tr.set_spaces_update(c.t("spaces.update").into());
    tr.set_spaces_open(c.t("spaces.open").into());
    tr.set_spaces_save_open(c.t("spaces.save_open").into());
    tr.set_spaces_discard_open(c.t("spaces.discard_open").into());
    tr.set_delivery_group_names(c.t("delivery.group_names").into());
    tr.set_delivery_group_names_auto(c.t("delivery.group_names_auto").into());
    tr.set_delivery_rename(c.t("delivery.rename").into());
    tr.set_delivery_open_result(c.t("delivery.open_result").into());
    tr.set_delivery_copy_result(c.t("delivery.copy_result").into());
    tr.set_delivery_back(c.t("delivery.back").into());
    tr.set_delivery_hash(c.t("delivery.hash").into());
    tr.set_delivery_help(c.t("delivery.help").into());
    tr.set_delivery_destination(c.t("delivery.destination").into());
    tr.set_delivery_grouped(c.t("delivery.grouped").into());
    tr.set_delivery_flat(c.t("delivery.flat").into());
    tr.set_delivery_relative(c.t("delivery.relative").into());
    tr.set_delivery_root(c.t("delivery.root").into());
    tr.set_delivery_prepare(c.t("delivery.prepare").into());
    tr.set_delivery_publish(c.t("delivery.publish").into());
    tr.set_delivery_waiting(c.t("delivery.waiting").into());
    tr.set_basket_select_all(c.t("basket.select_all").into());
    tr.set_basket_clear(c.t("basket.clear").into());
    tr.set_basket_remove(c.t("basket.remove").into());
    tr.set_basket_save_list(c.t("basket.save_list").into());
    tr.set_basket_open_list(c.t("basket.open_list").into());
    tr.set_destination_radar_browse(c.t("destination_radar.browse").into());
    tr.set_drop_select_destination(c.t("drop.select_destination").into());
    tr.set_comparison_select_different_tip(c.t("slint.comparison.select_different_tip").into());
    tr.set_comparison_select_only_here_tip(c.t("slint.comparison.select_only_here_tip").into());
    tr.set_comparison_copy_tip(c.t("slint.comparison.copy_tip").into());
    tr.set_comparison_move_tip(c.t("slint.comparison.move_tip").into());
    tr.set_comparison_link_on_tip(c.t("slint.comparison.link_on_tip").into());
    tr.set_comparison_link_off_tip(c.t("slint.comparison.link_off_tip").into());
    tr.set_comparison_hide_equal_tip(c.t("slint.comparison.hide_equal_tip").into());
    tr.set_sync_title(c.t("sync.title").into());
    tr.set_sync_left(c.t("sync.left").into());
    tr.set_sync_right(c.t("sync.right").into());
    tr.set_sync_swap(c.t("sync.swap").into());
    tr.set_sync_left_to_right(c.t("sync.left_to_right").into());
    tr.set_sync_right_to_left(c.t("sync.right_to_left").into());
    tr.set_sync_bidirectional(c.t("sync.bidirectional").into());
    tr.set_sync_delete_extras(c.t("sync.delete_extras").into());
    tr.set_sync_planning(c.t("sync.planning").into());
    tr.set_sync_no_changes(c.t("sync.no_changes").into());
    tr.set_sync_apply(c.t("sync.apply").into());
    tr.set_ctx_synchronize(c.t("sync.context").into());
    tr.set_ctx_add_basket(c.t("basket.add").into());
    tr.set_ctx_transform_text(c.t("text_transform.context").into());
    tr.set_text_transform_title(c.t("text_transform.title").into());
    tr.set_text_transform_files(c.t("text_transform.files").into());
    tr.set_text_transform_detected(c.t("text_transform.detected").into());
    tr.set_text_transform_line_ending(c.t("text_transform.line_ending").into());
    tr.set_text_transform_encoding(c.t("text_transform.encoding").into());
    tr.set_text_transform_final(c.t("text_transform.final").into());
    tr.set_text_transform_preserve(c.t("text_transform.preserve").into());
    tr.set_text_transform_ensure(c.t("text_transform.ensure").into());
    tr.set_text_transform_remove(c.t("text_transform.remove").into());
    tr.set_text_transform_trim(c.t("text_transform.trim").into());
    tr.set_text_transform_apply(c.t("text_transform.apply").into());
    tr.set_text_transform_windows(c.t("text_transform.windows").into());
    tr.set_text_transform_unix(c.t("text_transform.unix").into());
    tr.set_text_transform_mac_classic(c.t("text_transform.mac_classic").into());
    // Panel rico de operaciones.
    tr.set_ops_idle(c.t("ops.idle").into());
    tr.set_ops_in_progress(c.t("ops.in_progress").into());
    tr.set_ops_queued(c.t("ops.queued").into());
    tr.set_ops_history(c.t("ops.history").into());
    tr.set_ops_pause(c.t("ops.pause").into());
    tr.set_ops_resume(c.t("ops.resume").into());
    tr.set_ops_skip(c.t("ops.skip_file").into());
    tr.set_ops_cancel(c.t("ops.cancel").into());
    tr.set_ops_history_fold(c.t("ops.history_fold").into());
    tr.set_ops_history_unfold(c.t("ops.history_unfold").into());
    tr.set_ops_waiting(c.t("ops.waiting").into());
    tr.set_ops_calculating(c.t("ops.calculating").into());
    tr.set_ops_verb_copy(c.t("ops.verb_copy").into());
    tr.set_ops_verb_move(c.t("ops.verb_move").into());
    tr.set_ops_verb_delete(c.t("ops.verb_delete").into());
    tr.set_ops_verb_compress(c.t("ops.verb_compress").into());
    tr.set_ops_verb_extract(c.t("ops.verb_extract").into());
    tr.set_ops_verb_other(c.t("ops.verb_other").into());
    tr.set_ops_view_files(c.t("ops.view_files").into());
    tr.set_ops_files_word(c.t("ops.files_word").into());
    tr.set_ops_file_singular(c.t("ops.file_singular").into());
    tr.set_ops_folders_word(c.t("ops.folders_word").into());
    tr.set_ops_folder_singular(c.t("ops.folder_singular").into());
    tr.set_ops_entries_word(c.t("ops.entries_word").into());
    tr.set_ops_entry_singular(c.t("ops.entry_singular").into());
    tr.set_ops_file_list_title(c.t("ops.file_list_title").into());
    tr.set_ops_file_skipped(c.t("ops.file_skipped").into());
    tr.set_ops_file_failed(c.t("ops.file_failed").into());
    tr.set_ops_close(c.t("ops.close").into());
    // Cancelar todas las operaciones (PUNTO 2).
    tr.set_ops_cancel_all(c.t("ops.cancel_all").into());
    tr.set_ops_cancel_all_title(c.t("ops.cancel_all_title").into());
    tr.set_ops_cancel_all_q(c.t("ops.cancel_all_q").into());
    tr.set_ops_cancel_all_yes(c.t("ops.cancel_all_yes").into());
    tr.set_ops_cancel_all_no(c.t("ops.cancel_all_no").into());
    // Encabezado enriquecido del popup de archivos (PUNTO 3).
    tr.set_ops_file_origin(c.t("ops.file_origin").into());
    tr.set_ops_file_dest(c.t("ops.file_dest").into());
    tr.set_ops_file_total(c.t("ops.file_total").into());
    tr.set_ops_file_stats_done(c.t("ops.file_stats_done").into());
    tr.set_ops_file_stats_skipped(c.t("ops.file_stats_skipped").into());
    tr.set_ops_file_stats_failed(c.t("ops.file_stats_failed").into());
    tr.set_ops_file_kind_copy(c.t("ops.file_kind_copy").into());
    tr.set_ops_file_kind_move(c.t("ops.file_kind_move").into());
    tr.set_ops_file_kind_other(c.t("ops.file_kind_other").into());
    tr.set_ops_kind_compress(c.t("ops.kind_compress").into());
    tr.set_ops_kind_extract(c.t("ops.kind_extract").into());
    // Encabezados de columnas.
    tr.set_col_name(c.t("slint.col.name").into());
    tr.set_col_ext(c.t("slint.col.ext").into());
    tr.set_col_size(c.t("slint.col.size").into());
    tr.set_col_modified(c.t("slint.col.modified").into());
    // Diálogos de operaciones.
    tr.set_dlg_delete_permanent_pre(c.t("slint.dialog.delete_permanent_pre").into());
    tr.set_dlg_delete_permanent_suf(c.t("slint.dialog.delete_permanent_suf").into());
    tr.set_dlg_delete_trash_pre(c.t("slint.dialog.delete_trash_pre").into());
    tr.set_dlg_delete_trash_suf(c.t("slint.dialog.delete_trash_suf").into());
    tr.set_dlg_no_undo(c.t("slint.dialog.no_undo").into());
    tr.set_dlg_cancel(c.t("slint.dialog.cancel").into());
    tr.set_dlg_clipboard_history(c.t("action.paste_history").into());
    tr.set_ctx_export_clipboard(c.t("export.clipboard").into());
    tr.set_ctx_export_file(c.t("export.file").into());
    tr.set_ctx_export_clipboard_comma(c.t("export.clipboard_comma").into());
    tr.set_ctx_export_file_comma(c.t("export.file_comma").into());
    tr.set_dlg_delete(c.t("slint.dialog.delete").into());
    tr.set_dlg_apply_all(c.t("slint.dialog.apply_all").into());
    tr.set_dlg_skip(c.t("slint.dialog.skip").into());
    tr.set_dlg_rename(c.t("slint.dialog.rename").into());
    tr.set_dlg_overwrite(c.t("slint.dialog.overwrite").into());
    tr.set_dlg_conflict_cancel_all(c.t("slint.dialog.conflict_cancel_all").into());
    tr.set_dlg_conflict_from(c.t("slint.dialog.conflict_from").into());
    tr.set_dlg_conflict_to(c.t("slint.dialog.conflict_to").into());
    tr.set_dlg_conflict_existing(c.t("slint.dialog.conflict_existing").into());
    tr.set_dlg_conflict_incoming(c.t("slint.dialog.conflict_incoming").into());
    tr.set_dlg_conflict_question(c.t("slint.dialog.conflict_question").into());
    tr.set_dlg_kind_folder(c.t("slint.dialog.kind_folder").into());
    tr.set_dlg_kind_file(c.t("slint.dialog.kind_file").into());
    tr.set_dlg_keep_both(c.t("slint.dialog.keep_both").into());
    tr.set_dlg_more_options(c.t("slint.dialog.more_options").into());
    tr.set_dlg_fewer_options(c.t("slint.dialog.fewer_options").into());
    tr.set_dlg_overwrite_all(c.t("slint.dialog.overwrite_all").into());
    tr.set_dlg_skip_all(c.t("slint.dialog.skip_all").into());
    tr.set_dlg_skip_identical(c.t("slint.dialog.skip_identical").into());
    tr.set_dlg_rename_existing(c.t("slint.dialog.rename_existing").into());
    tr.set_dlg_rename_to_pre(c.t("slint.dialog.rename_to_pre").into());
    tr.set_dlg_rename_to_suf(c.t("slint.dialog.rename_to_suf").into());
    tr.set_dlg_folder_exists_pre(c.t("slint.dialog.folder_exists_pre").into());
    tr.set_dlg_folder_exists_suf(c.t("slint.dialog.folder_exists_suf").into());
    tr.set_dlg_folder_merge(c.t("slint.dialog.folder_merge").into());
    tr.set_dlg_folder_replace(c.t("slint.dialog.folder_replace").into());
    tr.set_dlg_folder_skip(c.t("slint.dialog.folder_skip").into());
    tr.set_dlg_folder_apply_all(c.t("slint.dialog.folder_apply_all").into());
    tr.set_dlg_links_title(c.t("slint.dialog.links_title").into());
    tr.set_dlg_links_found(c.t("slint.dialog.links_found").into());
    tr.set_dlg_links_recreate(c.t("slint.dialog.links_recreate").into());
    tr.set_dlg_links_recreate_info(c.t("slint.dialog.links_recreate_info").into());
    tr.set_dlg_links_uncreatable(c.t("slint.dialog.links_uncreatable").into());
    tr.set_dlg_links_skip(c.t("slint.dialog.links_skip").into());
    tr.set_dlg_links_skip_info(c.t("slint.dialog.links_skip_info").into());
    tr.set_dlg_links_content(c.t("slint.dialog.links_content").into());
    tr.set_dlg_links_content_info(c.t("slint.dialog.links_content_info").into());
    tr.set_dlg_links_total(c.t("slint.dialog.links_total").into());
    tr.set_dlg_links_measuring(c.t("slint.dialog.links_measuring").into());
    tr.set_dlg_links_too_large(c.t("slint.dialog.links_too_large").into());
    tr.set_dlg_links_unavailable(c.t("slint.dialog.links_unavailable").into());
    tr.set_dlg_links_refused(c.t("slint.dialog.links_refused").into());
    tr.set_dlg_invalid_name(c.t("slint.dialog.invalid_name").into());
    tr.set_dlg_name_taken(c.t("slint.dialog.name_taken").into());
    tr.set_dlg_accept(c.t("slint.dialog.accept").into());
    tr.set_dlg_create(c.t("slint.dialog.create").into());
    tr.set_dlg_paste_img(c.t("slint.dialog.paste_img").into());
    tr.set_dlg_paste_txt(c.t("slint.dialog.paste_txt").into());
    tr.set_dlg_resume_q(c.t("slint.dialog.resume_q").into());
    tr.set_dlg_resume(c.t("slint.dialog.resume").into());
    tr.set_dlg_discard(c.t("slint.dialog.discard").into());
    // Confirmar drop entre paneles (PUNTO 1b).
    tr.set_dlg_copy(c.t("slint.dialog.copy").into());
    tr.set_dlg_move(c.t("slint.dialog.move").into());
    tr.set_drop_confirm_title(c.t("slint.drop.confirm_title").into());
    tr.set_drop_confirm_copy(c.t("slint.drop.confirm_copy").into());
    tr.set_drop_confirm_move(c.t("slint.drop.confirm_move").into());
    tr.set_drop_confirm_more(c.t("slint.drop.confirm_more").into());
    tr.set_drop_no_ask_session(c.t("slint.drop.no_ask_session").into());
    tr.set_drop_no_ask_always(c.t("slint.drop.no_ask_always").into());
    // Menú contextual.
    tr.set_ctx_open(c.t("slint.ctx.open").into());
    // Submenú "Abrir ▸": "Abrir" reusa slint.ctx.open (mismo texto); Explorador reusa
    // slint.ctx.explorer. Solo hacen falta claves nuevas para las dos entradas de panel.
    tr.set_ctx_open_other_pane(c.t("slint.ctx.open_other_pane").into());
    tr.set_ctx_open_new_pane(c.t("slint.ctx.open_new_pane").into());
    tr.set_ctx_open_with(c.t("slint.ctx.open_with").into());
    tr.set_ctx_run_as_administrator(c.t("slint.ctx.run_as_administrator").into());
    tr.set_ctx_copy(c.t("slint.ctx.copy").into());
    tr.set_ctx_cut(c.t("slint.ctx.cut").into());
    tr.set_ctx_paste(c.t("slint.ctx.paste").into());
    tr.set_ctx_rename(c.t("slint.ctx.rename").into());
    tr.set_ctx_delete(c.t("slint.ctx.delete").into());
    tr.set_ctx_copy_names(c.t("slint.ctx.copy_names").into());
    tr.set_ctx_copy_path(c.t("slint.ctx.copy_path").into());
    tr.set_ctx_terminal_ps(c.t("slint.ctx.terminal_ps").into());
    tr.set_ctx_terminal_cmd(c.t("slint.ctx.terminal_cmd").into());
    tr.set_ctx_terminal_wt(c.t("slint.ctx.terminal_wt").into());
    tr.set_ctx_explorer(c.t("slint.ctx.explorer").into());
    tr.set_ctx_new_folder(c.t("slint.ctx.new_folder").into());
    tr.set_ctx_new_file(c.t("op.new_file").into());
    tr.set_ctx_more_windows(c.t("slint.ctx.more_windows").into());
    tr.set_ctx_compress(c.t("slint.ctx.compress").into());
    tr.set_ctx_extract_here(c.t("slint.ctx.extract_here").into());
    tr.set_ctx_extract_to(c.t("slint.ctx.extract_to").into());
    tr.set_missing_title(c.t("slint.missing.title").into());
    tr.set_missing_body(c.t("slint.missing.body").into());
    tr.set_missing_retry(c.t("slint.missing.retry").into());
    tr.set_missing_ancestor(c.t("slint.missing.ancestor").into());
    tr.set_missing_choose(c.t("slint.missing.choose").into());
    tr.set_missing_close(c.t("slint.missing.close").into());
    tr.set_missing_title_ejected(c.t("slint.missing.ejected_title").into());
    tr.set_missing_body_ejected(c.t("slint.missing.ejected_body").into());
    tr.set_view_hidden_tip(tip("slint.view.hidden_tip", Action::ToggleHidden));
    tr.set_view_show_hidden(c.t("slint.view.show_hidden").into());
    tr.set_view_show_system(c.t("slint.view.show_system").into());
    tr.set_view_hide_dotfiles(c.t("slint.view.hide_dotfiles").into());
    tr.set_filter_toggle_hide_tip(c.t("slint.filter.toggle_hide_tip").into());
    tr.set_search_title(c.t("slint.search.title").into());
    tr.set_search_tip(tip("slint.search.tip", Action::Find));
    tr.set_search_placeholder(c.t("slint.search.placeholder").into());
    tr.set_search_root(c.t("slint.search.root").into());
    tr.set_search_content(c.t("slint.search.content").into());
    tr.set_search_content_placeholder(c.t("slint.search.content_placeholder").into());
    tr.set_search_ignore_case(c.t("slint.search.ignore_case").into());
    tr.set_search_wildcards(c.t("slint.search.wildcards").into());
    tr.set_search_recursive(c.t("slint.search.recursive").into());
    tr.set_search_go(c.t("slint.search.go").into());
    tr.set_search_stop(c.t("slint.search.stop").into());
    tr.set_search_empty(c.t("slint.search.empty").into());
    tr.set_search_open_folder(c.t("slint.search.open_folder").into());
    tr.set_newfolder_title(c.t("slint.newfolder.title").into());
    tr.set_newfolder_in_dir(c.t("slint.newfolder.in_dir").into());
    tr.set_newfolder_hint(c.t("slint.newfolder.hint").into());
    tr.set_newfolder_create(c.t("slint.newfolder.create").into());
    tr.set_newfolder_cancel(c.t("slint.newfolder.cancel").into());
    tr.set_zipname_title(c.t("slint.zipname.title").into());
    // Ayuda (F1).
    tr.set_help_title(c.t("slint.help.title").into());
    tr.set_help_intro(c.t("slint.help.intro").into());
    tr.set_help_sec_panels(c.t("slint.help.sec_panels").into());
    tr.set_help_panels(c.t("slint.help.panels").into());
    tr.set_help_sec_nav(c.t("slint.help.sec_nav").into());
    tr.set_help_nav(c.t("slint.help.nav").into());
    tr.set_help_sec_cols(c.t("slint.help.sec_cols").into());
    tr.set_help_cols(c.t("slint.help.cols").into());
    tr.set_help_sec_ops(c.t("slint.help.sec_ops").into());
    tr.set_help_ops(c.t("slint.help.ops").into());
    tr.set_help_sec_layouts(c.t("slint.help.sec_layouts").into());
    tr.set_help_layouts(c.t("slint.help.layouts").into());
    tr.set_help_shortcuts(c.t("slint.help.shortcuts").into());
    tr.set_help_close(c.t("slint.help.close").into());
    // Paleta de comandos (Ctrl+P).
    tr.set_palette_placeholder(c.t("slint.palette.placeholder").into());
    tr.set_palette_help(c.t("slint.palette.help").into());
    // Ventana de renombrado por lotes (F5).
    tr.set_batch_title(c.t("slint.batch.title").into());
    tr.set_batch_template(c.t("slint.batch.template").into());
    tr.set_batch_find(c.t("slint.batch.find").into());
    tr.set_batch_replace(c.t("slint.batch.replace").into());
    tr.set_batch_regex(c.t("slint.batch.regex").into());
    tr.set_batch_include_ext(c.t("slint.batch.include_ext").into());
    tr.set_batch_case(c.t("slint.batch.case").into());
    tr.set_batch_case_none(c.t("slint.batch.case_none").into());
    tr.set_batch_case_lower(c.t("slint.batch.case_lower").into());
    tr.set_batch_case_upper(c.t("slint.batch.case_upper").into());
    tr.set_batch_case_title(c.t("slint.batch.case_title").into());
    tr.set_batch_counter(c.t("slint.batch.counter").into());
    tr.set_batch_counter_start(c.t("slint.batch.counter_start").into());
    tr.set_batch_counter_step(c.t("slint.batch.counter_step").into());
    tr.set_batch_col_before(c.t("slint.batch.col_before").into());
    tr.set_batch_col_after(c.t("slint.batch.col_after").into());
    tr.set_batch_collision(c.t("slint.batch.collision").into());
    tr.set_batch_invalid(c.t("slint.batch.invalid").into());
    tr.set_batch_non_utf8(c.t("slint.batch.non_utf8").into());
    tr.set_batch_items(c.t("slint.batch.items").into());
    tr.set_batch_apply(c.t("slint.batch.apply").into());
    // Menú/editor de columna (F2).
    tr.set_colmenu_sort_asc(c.t("slint.colmenu.sort_asc").into());
    tr.set_colmenu_sort_desc(c.t("slint.colmenu.sort_desc").into());
    tr.set_colmenu_filter(c.t("slint.colmenu.filter").into());
    tr.set_colmenu_clear_filter(c.t("slint.colmenu.clear_filter").into());
    tr.set_colmenu_hide(c.t("slint.colmenu.hide").into());
    tr.set_colmenu_move_left(c.t("slint.colmenu.move_left").into());
    tr.set_colmenu_move_right(c.t("slint.colmenu.move_right").into());
    tr.set_colfilter_contains(c.t("slint.colfilter.contains").into());
    tr.set_colfilter_case(c.t("slint.colfilter.case").into());
    tr.set_colfilter_min(c.t("slint.colfilter.min").into());
    tr.set_colfilter_max(c.t("slint.colfilter.max").into());
    tr.set_colfilter_types(c.t("slint.colfilter.types").into());
    tr.set_colfilter_no_ext(c.t("slint.colfilter.no_ext").into());
    tr.set_colfilter_apply(c.t("slint.colfilter.apply").into());
    tr.set_colfilter_clear(c.t("slint.colfilter.clear").into());
    tr.set_colfilter_size_hint(c.t("slint.colfilter.size_hint").into());
    tr.set_colfilter_date_hint(c.t("slint.colfilter.date_hint").into());
    tr.set_no_matches(c.t("slint.no_matches").into());
    // Paneles especiales.
    tr.set_tree_title(c.t("pane.tree.title").into());
    tr.set_inspector_title(c.t("pane.inspector.title").into());
    tr.set_inspector_no_selection(c.t("slint.inspector.no_selection").into());
    tr.set_inspector_name(c.t("slint.inspector.name").into());
    tr.set_inspector_kind(c.t("slint.inspector.kind").into());
    tr.set_inspector_size(c.t("slint.inspector.size").into());
    tr.set_inspector_calc_size(c.t("slint.inspector.calc_size").into());
    tr.set_inspector_unblock(c.t("provenance.unblock_title").into());
    tr.set_inspector_modified(c.t("slint.inspector.modified").into());
    tr.set_inspector_created(c.t("slint.inspector.created").into());
    tr.set_inspector_path(c.t("slint.inspector.path").into());
    // Metadata por tipo: solo el rótulo "Leyendo…" se usa directo en el .slint (las etiquetas de
    // cada campo se resuelven en Rust con `config.t` al construir el VM).
    tr.set_meta_loading(c.t("meta.loading").into());
    tr.set_history_title(c.t("pane.history.title").into());
    tr.set_history_empty(c.t("slint.history.empty").into());
    tr.set_history_undo(c.t("slint.history.undo").into());
    tr.set_history_undone(c.t("slint.history.undone").into());
    tr.set_slint_undo_confirm_title(c.t("slint.undo.confirm_title").into());
    tr.set_fav_title(c.t("pane.favorites.title").into());
    tr.set_fav_empty(c.t("slint.fav.empty").into());
    tr.set_fav_recents(c.t("slint.fav.recents").into());
    tr.set_recents_most_used(c.t("slint.recents.most_used").into());
    tr.set_add_recents(c.t("slint.add.recents").into());
    // Favoritos editables (panel árbol + menú ▾ del toolbar).
    tr.set_fav_menu_tip(tip("fav.menu_tip", Action::FavoritesMenu));
    tr.set_fav_new_group(c.t("fav.new_group").into());
    tr.set_fav_rename(c.t("fav.rename").into());
    tr.set_fav_delete(c.t("fav.delete").into());
    tr.set_fav_move_to(c.t("fav.move_to").into());
    tr.set_fav_root(c.t("fav.root").into());
    tr.set_preview_title(c.t("pane.preview.title").into());
    tr.set_preview_select(c.t("slint.preview.select").into());
    tr.set_preview_truncated(c.t("slint.preview.truncated").into());
    tr.set_preview_text_info(c.t("slint.preview.text_info").into());
    // Menú de dirección del botón "+".
    tr.set_split_right(c.t("slint.split.right").into());
    tr.set_split_down(c.t("slint.split.down").into());
    tr.set_split_left(c.t("slint.split.left").into());
    tr.set_split_up(c.t("slint.split.up").into());
    // Otros.
    tr.set_fav_pin(c.t("slint.fav.pin").into());
    tr.set_pane_drag_tip(c.t("slint.pane.drag_tip").into());
    tr.set_pane_close_tip(c.t("slint.pane.close_tip").into());
    tr.set_tab_menu_close(c.t("slint.tab.close").into());
    tr.set_tab_menu_detach(c.t("slint.tab.detach").into());
    tr.set_tab_menu_reopen(c.t("action.reopen_closed_tab").into());
    tr.set_tab_drag_tip(c.t("slint.tab.drag_tip").into());
    tr.set_drop_as_tab(c.t("slint.drop.as_tab").into());
    // Ventana de configuración.
    tr.set_cfg_title(c.t("settings.title").into());
    tr.set_cfg_close(c.t("slint.cfg.close").into());
    tr.set_cfg_cat_general(c.t("slint.cfg.cat_general").into());
    tr.set_cfg_cat_ops(c.t("slint.cfg.cat_ops").into());
    tr.set_cfg_cat_paste(c.t("slint.cfg.cat_paste").into());
    tr.set_cfg_cat_appearance(c.t("slint.cfg.cat_appearance").into());
    tr.set_cfg_cat_shortcuts(c.t("slint.cfg.cat_shortcuts").into());
    tr.set_cfg_cat_import(c.t("slint.cfg.cat_import").into());
    tr.set_cfg_cat_about(c.t("slint.cfg.cat_about").into());
    tr.set_cfg_cat_advanced(c.t("slint.cfg.cat_advanced").into());
    tr.set_cfg_cat_preview(c.t("slint.cfg.cat_preview").into());
    tr.set_cfg_search(c.t("slint.cfg.search").into());
    tr.set_cfg_nav_interface(c.t("slint.cfg.nav.interface").into());
    tr.set_cfg_nav_files(c.t("slint.cfg.nav.files").into());
    tr.set_cfg_nav_system(c.t("slint.cfg.nav.system").into());
    tr.set_cfg_grp_panels(c.t("slint.cfg.grp.panels").into());
    tr.set_cfg_grp_bar(c.t("slint.cfg.grp.bar").into());
    tr.set_cfg_grp_window(c.t("slint.cfg.grp.window").into());
    tr.set_cfg_grp_listing(c.t("slint.cfg.grp.listing").into());
    tr.set_cfg_grp_performance(c.t("slint.cfg.grp.performance").into());
    tr.set_cfg_grp_by_extension(c.t("slint.cfg.grp.by_extension").into());
    tr.set_cfg_grp_copy(c.t("slint.cfg.grp.copy").into());
    tr.set_cfg_grp_confirm(c.t("slint.cfg.grp.confirm").into());
    tr.set_cfg_grp_progress(c.t("slint.cfg.grp.progress").into());
    tr.set_cfg_grp_text(c.t("slint.cfg.grp.text").into());
    tr.set_cfg_grp_image(c.t("slint.cfg.grp.image").into());
    tr.set_cfg_grp_anywhere(c.t("slint.cfg.grp.anywhere").into());
    tr.set_cfg_grp_inside(c.t("slint.cfg.grp.inside").into());
    tr.set_cfg_grp_transfer(c.t("slint.cfg.grp.transfer").into());
    tr.set_cfg_grp_power(c.t("slint.cfg.grp.power").into());
    tr.set_cfg_grp_history(c.t("slint.cfg.grp.history").into());
    tr.set_cfg_grp_data(c.t("slint.cfg.grp.data").into());
    tr.set_cfg_footer_custom(c.t("slint.cfg.footer_custom").into());
    tr.set_cfg_filter_ext(c.t("slint.cfg.filter_ext").into());
    tr.set_cfg_filter_object(c.t("slint.cfg.filter_object").into());
    tr.set_cfg_preview_remove(c.t("slint.cfg.preview_remove").into());
    tr.set_cfg_export(c.t("slint.cfg.export").into());
    tr.set_theme_delete_confirm(c.t("slint.theme.delete_confirm").into());
    tr.set_fonts_other(c.t("fonts.other").into());
    tr.set_cfg_filter_action(c.t("settings.shortcuts.search").into());
    tr.set_cfg_preview_on(c.t("slint.cfg.preview_on").into());
    tr.set_cfg_preview_as(c.t("slint.cfg.preview_as").into());
    tr.set_cfg_preview_add(c.t("slint.cfg.preview_add").into());
    tr.set_cfg_preview_add_ph(c.t("slint.cfg.preview_add_ph").into());
    tr.set_cfg_preview_add_title(c.t("slint.cfg.preview_add_title").into());
    tr.set_cfg_preview_as_ph(c.t("slint.cfg.preview_as_ph").into());
    tr.set_preview_view_auto(c.t("slint.preview.view_auto").into());
    tr.set_preview_view_text(c.t("slint.preview.view_text").into());
    tr.set_preview_content(c.t("slint.preview.content").into());
    tr.set_preview_view_image(c.t("slint.preview.view_image").into());
    tr.set_preview_view_code(c.t("slint.preview.view_code").into());
    tr.set_preview_lang(c.t("slint.preview.lang").into());
    tr.set_preview_open_tip(c.t("slint.preview.open_tip").into());
    tr.set_preview_loading(c.t("slint.preview.loading").into());
    tr.set_preview_cancel(c.t("slint.preview.cancel").into());
    tr.set_preview_cancel_tip(c.t("slint.preview.cancel_tip").into());
    tr.set_preview_copy_tip(c.t("slint.preview.copy_tip").into());
    tr.set_preview_image_fit_tip(c.t("slint.preview.image_fit_tip").into());
    tr.set_preview_animation_pause(c.t("slint.preview.animation_pause").into());
    tr.set_preview_animation_resume(c.t("slint.preview.animation_resume").into());
    tr.set_preview_animation_repeat(c.t("slint.preview.animation_repeat").into());
    tr.set_preview_image_natural_tip(c.t("slint.preview.image_natural_tip").into());
    tr.set_preview_wrap_on_tip(c.t("slint.preview.wrap_on_tip").into());
    tr.set_preview_text_too_tall(c.t("slint.preview.text_too_tall").into());
    tr.set_preview_wrap_off_tip(c.t("slint.preview.wrap_off_tip").into());
    tr.set_preview_reset_view_tip(c.t("slint.preview.reset_view_tip").into());
    tr.set_preview_mesh_color(c.t("slint.preview.mesh_color").into());
    tr.set_preview_mesh_source(c.t("slint.preview.mesh_source").into());
    tr.set_preview_mesh_blue(c.t("slint.preview.mesh_blue").into());
    tr.set_preview_mesh_white(c.t("slint.preview.mesh_white").into());
    tr.set_preview_mesh_warm(c.t("slint.preview.mesh_warm").into());
    tr.set_preview_mesh_surface(c.t("slint.preview.mesh_surface").into());
    tr.set_preview_mesh_solid(c.t("slint.preview.mesh_solid").into());
    tr.set_preview_mesh_edges(c.t("slint.preview.mesh_edges").into());
    tr.set_preview_mesh_wire(c.t("slint.preview.mesh_wire").into());
    tr.set_preview_mesh_controls_tip(c.t("slint.preview.mesh_controls_tip").into());
    tr.set_cfg_ops_display(c.t("slint.cfg.ops_display").into());
    tr.set_cfg_ops_display_panel(c.t("slint.cfg.ops_display_panel").into());
    tr.set_cfg_ops_display_modal(c.t("slint.cfg.ops_display_modal").into());
    tr.set_cfg_ops_display_always(c.t("slint.cfg.ops_display_always").into());
    tr.set_cfg_paste_image_fmt(c.t("settings.paste.image_fmt").into());
    tr.set_cfg_paste_image_name(c.t("settings.paste.image_name").into());
    tr.set_cfg_paste_jpg_quality(c.t("settings.paste.jpg_quality").into());
    tr.set_cfg_paste_fmt_png(c.t("slint.cfg.paste_fmt_png").into());
    tr.set_cfg_paste_fmt_jpg(c.t("slint.cfg.paste_fmt_jpg").into());
    tr.set_cfg_tray_enabled(c.t("slint.cfg.tray_enabled").into());
    tr.set_cfg_close_to_tray(c.t("slint.cfg.close_to_tray").into());
    tr.set_cfg_global_hotkey(c.t("slint.cfg.global_hotkey").into());
    tr.set_cfg_new_items_at_end(c.t("slint.cfg.new_items_at_end").into());
    tr.set_cfg_low_power(c.t("slint.cfg.low_power").into());
    tr.set_cfg_low_power_auto(c.t("slint.cfg.low_power_auto").into());
    tr.set_cfg_low_power_always(c.t("slint.cfg.low_power_always").into());
    tr.set_cfg_low_power_never(c.t("slint.cfg.low_power_never").into());
    tr.set_cfg_factory_reset(c.t("slint.cfg.factory_reset").into());
    tr.set_cfg_factory_reset_confirm(c.t("slint.cfg.factory_reset_confirm").into());
    // Auto-resaltado (Previsualización) + pie de panel + Home (Avanzado).
    tr.set_cfg_auto_highlight(c.t("slint.cfg.auto_highlight").into());
    tr.set_cfg_preview_economical(c.t("slint.cfg.preview_economical").into());
    tr.set_cfg_tip_preview_economical(c.t("slint.cfg.tip_preview_economical").into());
    tr.set_cfg_preview_text_limit(c.t("slint.cfg.preview_text_limit").into());
    tr.set_cfg_tip_preview_text_limit(c.t("slint.cfg.tip_preview_text_limit").into());
    tr.set_preview_force(c.t("slint.preview.force").into());
    tr.set_preview_force_hint(c.t("slint.preview.force_hint").into());
    tr.set_preview_use_naygo(c.t("slint.preview.use_naygo").into());
    tr.set_cfg_preview_image_limit(c.t("slint.cfg.preview_image_limit").into());
    tr.set_cfg_tip_preview_image_limit(c.t("slint.cfg.tip_preview_image_limit").into());
    tr.set_cfg_image_limit_standard(c.t("slint.cfg.image_limit_standard").into());
    tr.set_cfg_image_limit_high(c.t("slint.cfg.image_limit_high").into());
    tr.set_cfg_image_limit_maximum(c.t("slint.cfg.image_limit_maximum").into());
    tr.set_cfg_drive_usage(c.t("slint.cfg.drive_usage").into());
    tr.set_cfg_tip_drive_usage(c.t("slint.cfg.tip_drive_usage").into());
    tr.set_cfg_drive_low(c.t("slint.cfg.drive_low").into());
    tr.set_cfg_tip_drive_low(c.t("slint.cfg.tip_drive_low").into());
    tr.set_cfg_drive_low_off(c.t("slint.cfg.drive_low_off").into());
    tr.set_cfg_footer_section(c.t("slint.cfg.footer_section").into());
    tr.set_cfg_footer_enabled(c.t("slint.cfg.footer_enabled").into());
    tr.set_cfg_footer_template(c.t("slint.cfg.footer_template").into());
    tr.set_cfg_footer_preset_compact(c.t("slint.cfg.footer_preset_compact").into());
    tr.set_cfg_footer_preset_full(c.t("slint.cfg.footer_preset_full").into());
    tr.set_cfg_footer_preset_disk(c.t("slint.cfg.footer_preset_disk").into());
    tr.set_cfg_footer_preset_selection(c.t("slint.cfg.footer_preset_selection").into());
    tr.set_cfg_footer_preset_custom(c.t("slint.cfg.footer_preset_custom").into());
    tr.set_cfg_footer_tokens(c.t("slint.cfg.footer_tokens").into());
    tr.set_cfg_footer_preview(c.t("slint.cfg.footer_preview").into());
    tr.set_cfg_home_dir(c.t("slint.cfg.home_dir").into());
    tr.set_cfg_home_dir_empty(c.t("slint.cfg.home_dir_empty").into());
    tr.set_cfg_home_dir_browse(c.t("slint.cfg.home_dir_browse").into());
    // Sección "Acerca de".
    tr.set_about_version(c.t("slint.about.version").into());
    tr.set_about_author(c.t("about.author").into());
    tr.set_about_company(c.t("about.company").into());
    tr.set_about_license(c.t("about.license").into());
    tr.set_about_stack(c.t("slint.about.stack").into());
    tr.set_about_notices(c.t("slint.about.notices").into());
    tr.set_about_repo(c.t("about.repo").into());
    tr.set_about_news_title(c.t("slint.about.news_title").into());
    tr.set_about_no_notes(c.t("slint.about.no_notes").into());
    tr.set_about_egg_message(c.t("about.egg_message").into());
    tr.set_cfg_show_parent(c.t("settings.show_parent").into());
    tr.set_cfg_icon_only(c.t("settings.icon_only").into());
    tr.set_cfg_bar_position(c.t("settings.bar_position").into());
    tr.set_cfg_bar_top(c.t("settings.bar.top").into());
    tr.set_cfg_bar_side(c.t("settings.bar.side").into());
    tr.set_cfg_size_no_subdirs(c.t("slint.cfg.size_no_subdirs").into());
    tr.set_cfg_autostart(c.t("slint.cfg.autostart").into());
    tr.set_cfg_autostart_minimized(c.t("slint.cfg.autostart_minimized").into());
    tr.set_cfg_default_table(c.t("slint.cfg.default_table").into());
    tr.set_cfg_default_table_save(c.t("slint.cfg.default_table_save").into());
    tr.set_cfg_default_table_clear(c.t("slint.cfg.default_table_clear").into());
    tr.set_cfg_default_table_on(c.t("slint.cfg.default_table_on").into());
    tr.set_cfg_default_table_off(c.t("slint.cfg.default_table_off").into());
    tr.set_cfg_date_format(c.t("slint.cfg.date_format").into());
    tr.set_cfg_size_format(c.t("slint.cfg.size_format").into());
    tr.set_cfg_size_auto(c.t("slint.cfg.size_auto").into());
    tr.set_cfg_size_bytes(c.t("slint.cfg.size_bytes").into());
    tr.set_cfg_size_kb(c.t("slint.cfg.size_kb").into());
    tr.set_cfg_size_mb(c.t("slint.cfg.size_mb").into());
    tr.set_cfg_row_density(c.t("slint.cfg.row_density").into());
    tr.set_cfg_density_compact(c.t("slint.cfg.density_compact").into());
    tr.set_cfg_density_comfortable(c.t("slint.cfg.density_comfortable").into());
    tr.set_deep_view(c.t("slint.deep.view").into());
    tr.set_deep_view_tip(c.t("slint.deep.view_tip").into());
    tr.set_history(c.t("slint.history.label").into());
    tr.set_history_recent_empty(c.t("slint.history.recent_empty").into());
    tr.set_cfg_recent_limit(c.t("slint.cfg.recent_limit").into());
    tr.set_cfg_frequent_dirs_limit(c.t("slint.cfg.frequent_dirs_limit").into());
    tr.set_cfg_tip_frequent_dirs_limit(c.t("slint.cfg.tip.frequent_dirs_limit").into());
    tr.set_cfg_ops_mode(c.t("slint.cfg.ops_mode").into());
    tr.set_cfg_ops_queue(c.t("slint.cfg.ops_queue").into());
    tr.set_cfg_ops_parallel(c.t("slint.cfg.ops_parallel").into());
    tr.set_cfg_window_title(c.t("slint.cfg.window_title").into());
    tr.set_cfg_tip_window_title(c.t("slint.cfg.tip.window_title").into());
    tr.set_cfg_title_app(c.t("slint.cfg.title_app").into());
    tr.set_cfg_title_app_path(c.t("slint.cfg.title_app_path").into());
    tr.set_cfg_title_path(c.t("slint.cfg.title_path").into());
    tr.set_cfg_title_folder_app(c.t("slint.cfg.title_folder_app").into());
    tr.set_cfg_confirm_trash(c.t("slint.cfg.confirm_trash").into());
    tr.set_cfg_confirm_drop(c.t("slint.cfg.confirm_drop").into());
    tr.set_cfg_verify_after_copy(c.t("slint.cfg.verify_after_copy").into());
    tr.set_cfg_confirm_external_drop(c.t("slint.cfg.confirm_external_drop").into());
    tr.set_cfg_skip_external_drop_session(c.t("slint.cfg.skip_external_drop_session").into());
    tr.set_cfg_show_op_summary(c.t("slint.cfg.show_op_summary").into());
    tr.set_cfg_auto_hide_operations(c.t("slint.cfg.auto_hide_operations").into());
    tr.set_cfg_tip_auto_hide_operations(c.t("slint.cfg.tip.auto_hide_operations").into());
    tr.set_cfg_paste_confirm(c.t("slint.cfg.paste_confirm").into());
    tr.set_cfg_paste_name(c.t("slint.cfg.paste_name").into());
    tr.set_cfg_paste_ext(c.t("slint.cfg.paste_ext").into());
    tr.set_cfg_theme(c.t("slint.cfg.theme").into());
    tr.set_cfg_theme_preview(c.t("slint.cfg.theme_preview").into());
    tr.set_cfg_animations(c.t("slint.cfg.animations").into());
    // Editor de temas.
    tr.set_theme_customize(c.t("slint.theme.customize").into());
    tr.set_theme_edit(c.t("slint.theme.edit").into());
    tr.set_theme_delete(c.t("slint.theme.delete").into());
    tr.set_theme_save(c.t("slint.theme.save").into());
    tr.set_theme_restore(c.t("slint.theme.restore").into());
    tr.set_theme_copy_suffix(c.t("slint.theme.copy_suffix").into());
    tr.set_theme_more_colors(c.t("slint.theme.more_colors").into());
    tr.set_theme_standard_colors(c.t("slint.theme.standard_colors").into());
    tr.set_theme_name(c.t("slint.theme.name").into());
    tr.set_theme_base(c.t("slint.theme.base").into());
    tr.set_theme_base_dark(c.t("slint.theme.base_dark").into());
    tr.set_theme_base_light(c.t("slint.theme.base_light").into());
    tr.set_theme_cancel(c.t("slint.theme.cancel").into());
    tr.set_theme_tok_accent(c.t("slint.theme.tok.accent").into());
    tr.set_theme_tok_panel_bg(c.t("slint.theme.tok.panel_bg").into());
    tr.set_theme_tok_row_bg(c.t("slint.theme.tok.row_bg").into());
    tr.set_theme_tok_row_alt_bg(c.t("slint.theme.tok.row_alt_bg").into());
    tr.set_theme_tok_text(c.t("slint.theme.tok.text").into());
    tr.set_theme_tok_text_dim(c.t("slint.theme.tok.text_dim").into());
    tr.set_theme_tok_selection_bg(c.t("slint.theme.tok.selection_bg").into());
    tr.set_theme_tok_active_bar(c.t("slint.theme.tok.active_bar").into());
    tr.set_theme_tok_error(c.t("slint.theme.tok.error").into());
    tr.set_theme_tok_highlight(c.t("slint.theme.tok.highlight").into());
    tr.set_theme_tok_icon_accent(c.t("slint.theme.tok.icon_accent").into());
    tr.set_theme_tok_border(c.t("slint.theme.tok.border").into());
    tr.set_theme_tok_row_inactive_bg(c.t("slint.theme.tok.row_inactive_bg").into());
    tr.set_theme_tok_active_panel_bg(c.t("slint.theme.tok.active_panel_bg").into());
    tr.set_theme_tok_inactive_panel_bg(c.t("slint.theme.tok.inactive_panel_bg").into());
    tr.set_theme_tok_toolbar_bg(c.t("slint.theme.tok.toolbar_bg").into());
    tr.set_theme_group_surfaces(c.t("slint.theme.group.surfaces").into());
    tr.set_theme_group_rows(c.t("slint.theme.group.rows").into());
    tr.set_theme_group_text(c.t("slint.theme.group.text").into());
    tr.set_theme_group_interaction(c.t("slint.theme.group.interaction").into());
    tr.set_theme_group_alerts(c.t("slint.theme.group.alerts").into());
    tr.set_theme_flat_inactive(c.t("slint.theme.flat_inactive").into());
    tr.set_theme_use_inactive_row_color(c.t("slint.theme.use_inactive_row_color").into());
    tr.set_cfg_language(c.t("slint.cfg.language").into());
    tr.set_cfg_icon_set(c.t("slint.cfg.icon_set").into());
    tr.set_cfg_system_file_icons(c.t("slint.cfg.system_file_icons").into());
    tr.set_cfg_capturing(c.t("settings.shortcuts.capturing").into());
    tr.set_cfg_press(c.t("slint.cfg.press").into());
    tr.set_cfg_no_shortcut(c.t("settings.shortcuts.none").into());
    tr.set_cfg_change(c.t("slint.cfg.change").into());
    tr.set_cfg_reset(c.t("slint.cfg.reset").into());
    tr.set_cfg_reset_all(c.t("settings.shortcuts.reset_all").into());
    tr.set_cfg_export_hint(c.t("slint.cfg.export_hint").into());
    tr.set_cfg_export_lang(c.t("slint.cfg.export_lang").into());
    tr.set_cfg_export_theme(c.t("slint.cfg.export_theme").into());
    tr.set_cfg_export_config(c.t("slint.cfg.export_config").into());
    tr.set_cfg_import_lang(c.t("slint.cfg.import_lang").into());
    tr.set_cfg_import_theme(c.t("slint.cfg.import_theme").into());
    tr.set_cfg_import_config(c.t("slint.cfg.import_config").into());
    // Títulos de tópico de la pestaña Importar/Exportar.
    tr.set_cfg_ie_lang(c.t("slint.cfg.ie_lang").into());
    tr.set_cfg_ie_themes(c.t("slint.cfg.ie_themes").into());
    tr.set_cfg_ie_icons(c.t("slint.cfg.ie_icons").into());
    tr.set_cfg_ie_config(c.t("slint.cfg.ie_config").into());
    tr.set_cfg_config_dir(c.t("settings.config_dir").into());
    // Pestaña "Íconos" en la ventana de configuración.
    tr.set_cfg_cat_icons(c.t("slint.cfg.cat_icons").into());
    tr.set_ext_title(c.t("extensions.title").into());
    tr.set_ext_intro(c.t("extensions.intro").into());
    tr.set_ext_import(c.t("extensions.import").into());
    tr.set_ext_types(c.t("extensions.types").into());
    tr.set_ext_sheet(c.t("extensions.sheet").into());
    tr.set_ext_uninstall(c.t("extensions.uninstall").into());
    tr.set_ext_resume(c.t("extensions.resume").into());
    tr.set_ext_empty_title(c.t("extensions.empty_title").into());
    tr.set_ext_empty_body(c.t("extensions.empty_body").into());
    tr.set_ext_damaged_title(c.t("extensions.damaged_title").into());
    tr.set_ext_damaged_body(c.t("extensions.damaged_body").into());
    tr.set_ext_damaged_forget(c.t("extensions.damaged_forget").into());
    tr.set_ext_external_title(c.t("extensions.external_title").into());
    tr.set_ext_can(c.t("extensions.label.can").into());
    tr.set_ext_cannot(c.t("extensions.label.cannot").into());
    tr.set_ext_privacy(c.t("extensions.label.privacy").into());
    tr.set_ext_copied(c.t("extensions.copied").into());
    tr.set_ext_types_type(c.t("extensions.types.type").into());
    tr.set_ext_types_viewer(c.t("extensions.types.viewer").into());
    tr.set_icons_section_objects(c.t("settings.icons.section_objects").into());
    tr.set_icons_change(c.t("settings.icons.change").into());
    tr.set_icons_user_png(c.t("settings.icons.user_png").into());
    tr.set_icons_reset(c.t("settings.icons.reset").into());
    tr.set_icons_import(c.t("settings.icons.import").into());
    tr.set_icons_export(c.t("settings.icons.export").into());
    tr.set_icons_import_ok(c.t("settings.icons.import_ok").into());
    tr.set_icons_import_err(c.t("settings.icons.import_err").into());
    tr.set_icons_export_ok(c.t("settings.icons.export_ok").into());
    tr.set_icons_group_actions(c.t("settings.icons.group_actions").into());
    tr.set_icons_group_files(c.t("settings.icons.group_files").into());
    // Tooltips de ayuda (?) de las opciones de Configuración. Una clave por opción documentada.
    tr.set_cfg_tip_language(c.t("slint.cfg.tip.language").into());
    tr.set_cfg_tip_show_parent(c.t("slint.cfg.tip.show_parent").into());
    tr.set_cfg_tip_icon_only(c.t("slint.cfg.tip.icon_only").into());
    tr.set_cfg_tip_bar_position(c.t("slint.cfg.tip.bar_position").into());
    tr.set_cfg_tip_size_no_subdirs(c.t("slint.cfg.tip.size_no_subdirs").into());
    tr.set_cfg_tip_autostart(c.t("slint.cfg.tip.autostart").into());
    tr.set_cfg_tip_autostart_minimized(c.t("slint.cfg.tip.autostart_minimized").into());
    tr.set_cfg_tip_default_table(c.t("slint.cfg.tip.default_table").into());
    tr.set_cfg_tip_ops_mode(c.t("slint.cfg.tip.ops_mode").into());
    tr.set_cfg_tip_confirm_trash(c.t("slint.cfg.tip.confirm_trash").into());
    tr.set_cfg_tip_confirm_drop(c.t("slint.cfg.tip.confirm_drop").into());
    tr.set_cfg_tip_verify_after_copy(c.t("slint.cfg.tip.verify_after_copy").into());
    tr.set_cfg_tip_confirm_external_drop(c.t("slint.cfg.tip.confirm_external_drop").into());
    tr.set_cfg_tip_skip_external_drop_session(
        c.t("slint.cfg.tip.skip_external_drop_session").into(),
    );
    tr.set_cfg_tip_show_op_summary(c.t("slint.cfg.tip.show_op_summary").into());
    tr.set_cfg_tip_paste_confirm(c.t("slint.cfg.tip.paste_confirm").into());
    tr.set_cfg_tip_paste_name(c.t("slint.cfg.tip.paste_name").into());
    tr.set_cfg_tip_paste_ext(c.t("slint.cfg.tip.paste_ext").into());
    tr.set_cfg_tip_theme(c.t("slint.cfg.tip.theme").into());
    tr.set_cfg_tip_system_file_icons(c.t("slint.cfg.tip.system_file_icons").into());
    tr.set_cfg_tip_animations(c.t("slint.cfg.tip.animations").into());
    tr.set_cfg_tip_date_format(c.t("slint.cfg.tip.date_format").into());
    tr.set_cfg_tip_size_format(c.t("slint.cfg.tip.size_format").into());
    tr.set_cfg_tip_row_density(c.t("slint.cfg.tip.row_density").into());
    tr.set_cfg_tip_shortcuts(c.t("slint.cfg.tip.shortcuts").into());
    tr.set_cfg_tip_export_lang(c.t("slint.cfg.tip.export_lang").into());
    tr.set_cfg_tip_export_theme(c.t("slint.cfg.tip.export_theme").into());
    tr.set_cfg_tip_export_config(c.t("slint.cfg.tip.export_config").into());
    tr.set_cfg_tip_import_lang(c.t("slint.cfg.tip.import_lang").into());
    tr.set_cfg_tip_import_theme(c.t("slint.cfg.tip.import_theme").into());
    tr.set_cfg_tip_import_config(c.t("slint.cfg.tip.import_config").into());
    tr.set_cfg_tip_export_icons(c.t("slint.cfg.tip.export_icons").into());
    tr.set_cfg_tip_import_icons(c.t("slint.cfg.tip.import_icons").into());
    tr.set_cfg_tip_ops_display(c.t("slint.cfg.tip.ops_display").into());
    tr.set_cfg_tip_paste_image_fmt(c.t("slint.cfg.tip.paste_image_fmt").into());
    tr.set_cfg_tip_low_power(c.t("slint.cfg.tip.low_power").into());
    tr.set_cfg_tip_new_items_at_end(c.t("slint.cfg.tip.new_items_at_end").into());
    tr.set_cfg_tip_tray_enabled(c.t("slint.cfg.tip.tray_enabled").into());
    tr.set_cfg_tip_close_to_tray(c.t("slint.cfg.tip.close_to_tray").into());
    tr.set_cfg_tip_global_hotkey(c.t("slint.cfg.tip.global_hotkey").into());
    tr.set_cfg_tip_recent_limit(c.t("slint.cfg.tip.recent_limit").into());
    tr.set_cfg_tip_footer_enabled(c.t("slint.cfg.tip.footer_enabled").into());
    tr.set_cfg_tip_footer_template(c.t("slint.cfg.tip.footer_template").into());
    tr.set_cfg_tip_footer_custom(c.t("slint.cfg.tip.footer_custom").into());
    tr.set_cfg_tip_home_dir(c.t("slint.cfg.tip.home_dir").into());
    tr.set_cfg_tip_factory_reset(c.t("slint.cfg.tip.factory_reset").into());
    tr.set_cfg_tip_auto_highlight(c.t("slint.cfg.tip.auto_highlight").into());
    tr.set_cfg_tip_preview_table(c.t("slint.cfg.tip.preview_table").into());
    tr.set_cfg_tip_icon_set_base(c.t("slint.cfg.tip.icon_set_base").into());
    tr.set_cfg_tip_icon_objects(c.t("slint.cfg.tip.icon_objects").into());
    tr.set_splash_subtitle(c.t("splash.subtitle").into());
}

/// Textos de la ventana de bienvenida (`Splash`): solo el subtítulo. Es una ventana efímera con su
/// propia copia del global `Tr`; volcarle los ~750 textos de `apply` sería trabajo desperdiciado.
#[cfg(not(debug_assertions))]
pub fn apply_splash<'a, W>(splash: &'a W, c: &ConfigCtrl)
where
    W: ComponentHandle,
    Tr<'a>: Global<'a, W>,
{
    splash
        .global::<Tr>()
        .set_splash_subtitle(c.t("splash.subtitle").into());
}

#[cfg(test)]
mod tests {
    /// Propiedades de `Tr` que NO traduce `apply` a propósito: son muestras de formato de fecha
    /// (dígitos, iguales en todos los idiomas), no texto.
    const LANGUAGE_NEUTRAL_PROPS: [&str; 4] = [
        "cfg-date-iso-min",
        "cfg-date-iso",
        "cfg-date-dmy-min",
        "cfg-date-dmy",
    ];

    /// Cada propiedad `in property <string>` del global `Tr` (`i18n.slint`) debe tener su setter en
    /// este archivo: sin él, la UI se queda para siempre con el texto por defecto en español.
    #[test]
    fn every_tr_property_has_a_setter_in_apply() {
        let slint_source = include_str!("../../ui-gen/ui/i18n.slint");
        let rust_source = include_str!("i18n_keys.rs");
        let global_body = slint_source
            .split_once("export global Tr {")
            .and_then(|(_, rest)| {
                rest.split_once(
                    "
}",
                )
            })
            .map(|(body, _)| body)
            .expect("el global Tr debe existir en i18n.slint");
        let mut checked = 0;
        let mut missing = Vec::new();
        for line in global_body.lines() {
            let Some(rest) = line.trim().strip_prefix("in property <string> ") else {
                continue;
            };
            let name = rest
                .split([':', ';'])
                .next()
                .expect("split siempre devuelve un elemento")
                .trim();
            checked += 1;
            if LANGUAGE_NEUTRAL_PROPS.contains(&name) {
                continue;
            }
            let setter = format!("set_{}(", name.replace('-', "_"));
            if !rust_source.contains(&setter) {
                missing.push(name.to_string());
            }
        }
        assert!(
            checked > 500,
            "el parseo de Tr no encontró propiedades: {checked}"
        );
        assert!(
            missing.is_empty(),
            "propiedades de Tr sin setter en i18n_keys.rs: {missing:?}"
        );
    }
}
