//! Floating **Session Ledger** window using the shared [`floating_window`] title bar and
//! [`with_window_backdrop`] modal frame, with dual-theme split-pane interior layouts:
//! - **Gilded Bastion Dark:** Starlit Ribbon left rows (`ACTIVE` pinned card + `SESSIONS` list),
//!   Bastion Dossier hero card, 4 chamfered stat tiles, recessed `LATEST CONTEXT PREVIEW` box,
//!   and unboxed bottom action row.
//! - **Alabaster Citadel Light:** Indexed CAD left rows (`ACTIVE` `01` card + `SESSIONS` ledger),
//!   unified white dossier card with `#748BA3` header strip, 4 blueprint stat tiles, 20-segment
//!   `token` bar, inset cyan-notched preview box, and unboxed bottom action row.
//!
//! Displays `title`, `description`, `token` (PMM messages + compressed summary only, spelled out),
//! relative age (`Just now`, `12m ago`, `2h ago`, `3d ago`), `tags`, message count, and subagent
//! note count — intentionally omitting model and workspace/DB paths.

use crate::ai::chat::{ChatState, SummarySource, start_session_summary};
use crate::ai::pmm::db::{load_pmm_for_session, load_session_preview_messages};
use crate::ai::pmm::memory::format_tokens;
use crate::ai::sessions::{
    SessionMeta, create_and_activate_session, delete_session, export_session_md, fork_session,
    list_sessions, now_rfc3339, relative_age_label, switch_active_session, try_push_tag,
    update_session_meta,
};
use crate::ai::subagent_notes::count_meta_note_files;
use crate::ui::theme::UiPalette;
use crate::ui::theme::chat::SessionOrnament;
use crate::ui::theme::windows::with_window_backdrop;
use crate::ui::windows::floating_window;
use crate::{CCslipsApp, DB_PATH};
use eframe::egui;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const ACTIONS_HEIGHT: f32 = 34.0;
const ROW_HEIGHT: f32 = 76.0;
const ROW_GAP: f32 = 4.0;
const PREVIEW_MAX_MESSAGES: usize = 6;
const PREVIEW_MSG_MAX_CHARS: usize = 600;
const CACHE_TTL: Duration = Duration::from_secs(1);
const TRUNCATE_CACHE_MAX: usize = 128;

enum SessionAction {
    New,
    Select(String),
    Switch(String),
    Fork(String),
    Summarize(String),
    TogglePin(String),
    ExportMd(String),
    RequestDelete(String),
    ConfirmDelete(String),
    CancelDelete,
    AddTag { id: String, tag: String },
    RemoveTag { id: String, tag: String },
    CommitMeta(String),
}

type PreviewItems = Arc<Vec<(String, String)>>;
/// Keyed strictly on message content changes (`content_generation`) so compressing or resetting
/// compression never bumps `updated_at`.
type LiveContentSig = (String, usize, u64, usize, usize);
type ActivePreviewCache = (LiveContentSig, PreviewItems);
type InactivePreviewCache = (String, usize, String, PreviewItems);
type NotesCountCache = (PathBuf, String, Option<Instant>, usize);
type CanonRootCache = (String, Option<Instant>, Option<PathBuf>);
type FieldEditSnapshot = (String, String);
type TruncateCache = HashMap<(String, bool, u64, u32), String>;

fn is_gold_tag(tag: &str) -> bool {
    tag.eq_ignore_ascii_case("pinned")
}

pub(crate) fn ledger_win_id() -> egui::Id {
    egui::Id::new("ccslips_session_ledger_window")
}

/// Invalidates the cached sub-agent note file count (called when a wave saves new notes).
pub(crate) fn invalidate_notes_count_cache(ctx: &egui::Context) {
    let win_id = ledger_win_id();
    ctx.data_mut(|d| {
        d.remove_temp::<NotesCountCache>(win_id.with("notes_count_cache"));
    });
}

fn clear_preview_caches(ctx: &egui::Context, win_id: egui::Id, deleted_id: Option<&str>) {
    ctx.data_mut(|d| {
        if deleted_id.is_none() {
            d.remove_temp::<ActivePreviewCache>(win_id.with("active_preview_cache"));
        }
        d.remove_temp::<NotesCountCache>(win_id.with("notes_count_cache"));
        let drop_inactive = match (
            deleted_id,
            d.get_temp::<InactivePreviewCache>(win_id.with("inactive_preview_cache")),
        ) {
            (Some(target), Some((ref cid, _, _, _))) => cid == target,
            (None, _) => true,
            _ => false,
        };
        if drop_inactive {
            d.remove_temp::<InactivePreviewCache>(win_id.with("inactive_preview_cache"));
        }
    });
}

fn clear_on_close_caches(ctx: &egui::Context, win_id: egui::Id) {
    ctx.data_mut(|d| {
        d.remove_temp::<InactivePreviewCache>(win_id.with("inactive_preview_cache"));
        d.remove_temp::<TruncateCache>(win_id.with("truncate_cache"));
    });
}

/// Resolves and caches `fs::canonicalize(wd)` for [`CACHE_TTL`] inside `egui::Context`.
pub(crate) fn cached_canon_root(
    ctx: &egui::Context,
    win_id: egui::Id,
    wd: &str,
) -> Option<PathBuf> {
    if wd.is_empty() {
        return None;
    }
    let key = win_id.with("canon_root_cache");
    let now = Instant::now();
    if let Some((cached_wd, Some(ts), cached_root)) =
        ctx.data(|d| d.get_temp::<CanonRootCache>(key))
        && cached_wd == wd
        && now.duration_since(ts) < CACHE_TTL
    {
        return cached_root;
    }
    let resolved = fs::canonicalize(wd).ok();
    ctx.data_mut(|d| d.insert_temp(key, (wd.to_string(), Some(now), resolved.clone())));
    resolved
}

fn cached_notes_count(
    ctx: &egui::Context,
    win_id: egui::Id,
    canon_root: Option<&Path>,
    session_id: &str,
) -> usize {
    let Some(root) = canon_root else {
        return 0;
    };
    let key = win_id.with("notes_count_cache");
    let now = Instant::now();
    if let Some((cached_root, cid, Some(ts), count)) =
        ctx.data(|d| d.get_temp::<NotesCountCache>(key))
        && cached_root.as_path() == root
        && cid == session_id
        && now.duration_since(ts) < CACHE_TTL
    {
        return count;
    }
    let count = count_meta_note_files(root, session_id);
    ctx.data_mut(|d| {
        d.insert_temp(
            key,
            (root.to_path_buf(), session_id.to_string(), Some(now), count),
        );
    });
    count
}

fn normalize_preview_text(raw: &str) -> String {
    crate::utils::collapse_blank_lines_truncate_chars(raw, PREVIEW_MSG_MAX_CHARS)
}

/// Keeps the active session's cached stats and normalized preview snippets synchronized with
/// `chat.memory` without clobbering unblurred metadata edits or bumping `updated_at` on load
/// or compression changes. Returns an `Arc` so steady-state frames avoid cloning preview text.
fn sync_live_active_preview(
    ctx: &egui::Context,
    win_id: egui::Id,
    chat: &mut ChatState,
) -> PreviewItems {
    let msgs = chat.memory.messages();
    let last_user_len = msgs
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .and_then(|m| m.content.as_deref())
        .map_or(0, str::len);
    let last_asst_len = msgs
        .iter()
        .rev()
        .find(|m| m.role == "assistant")
        .and_then(|m| m.content.as_deref())
        .map_or(0, str::len);
    let active_id = chat.active_session.id.clone();
    let sig: LiveContentSig = (
        active_id.clone(),
        msgs.len(),
        chat.memory.content_generation(),
        last_user_len,
        last_asst_len,
    );
    let cache_id = win_id.with("active_preview_cache");
    let cached = ctx.data(|d| d.get_temp::<ActivePreviewCache>(cache_id));
    let same_session = cached.as_ref().is_some_and(|(prev, _)| prev.0 == active_id);
    let sig_changed = cached.as_ref().is_none_or(|(prev, _)| *prev != sig);

    // Content token count can change on compression even when `content_generation` does not.
    let expected_tokens = chat.memory.content_tokens();
    let needs_stats_refresh = sig_changed
        || chat.active_session.msg_count != msgs.len()
        || chat.active_session.token_count != expected_tokens
        || (!msgs.is_empty()
            && chat.active_session.preview_user.is_empty()
            && chat.active_session.preview_assistant.is_empty());

    // Only bump `updated_at` when conversation messages changed within the same observed session.
    let bump_updated = same_session && sig_changed;
    if needs_stats_refresh {
        chat.active_session
            .refresh_stats_from_memory(&chat.memory, bump_updated);
    }
    let items = if let Some((prev_sig, cached_items)) = cached
        && prev_sig == sig
    {
        cached_items
    } else {
        let mut normalized: Vec<(String, String)> = chat
            .memory
            .messages()
            .iter()
            .rev()
            .filter_map(|m| {
                let text = m.content.as_deref()?.trim();
                (!text.is_empty()).then(|| (m.role.clone(), normalize_preview_text(text)))
            })
            .take(PREVIEW_MAX_MESSAGES)
            .collect();
        normalized.reverse();
        let arc_items = Arc::new(normalized);
        ctx.data_mut(|d| d.insert_temp(cache_id, (sig, Arc::clone(&arc_items))));
        arc_items
    };
    chat.mirror_active_stats_to_list(bump_updated);
    if bump_updated {
        chat.sort_sessions_list();
    }
    items
}

/// Tracks original text on focus so `CommitMeta` fires only when a field actually changed.
fn track_meta_edit_commit(
    ctx: &egui::Context,
    win_id: egui::Id,
    sess_id: &str,
    field: &str,
    current: &str,
    resp: &egui::Response,
) -> bool {
    let key = win_id.with(("meta_edit_orig", field));
    if resp.gained_focus() {
        ctx.data_mut(|d| d.insert_temp(key, (sess_id.to_string(), current.to_string())));
    }
    if resp.lost_focus() {
        let orig = ctx.data_mut(|d| d.remove_temp::<FieldEditSnapshot>(key));
        return match orig {
            Some((orig_id, orig_val)) if orig_id == sess_id => orig_val != current,
            _ => resp.changed(),
        };
    }
    false
}

impl CCslipsApp {
    /// Returns the canonicalized workspace directory path if configured and accessible.
    pub(crate) fn canonical_workspace_root(&self) -> Option<PathBuf> {
        let wd = self.config.build.working_directory.trim();
        (!wd.is_empty())
            .then(|| fs::canonicalize(wd).ok())
            .flatten()
    }

    /// Commits any unblurred inline `title`/`description` edit before closing, switching,
    /// exporting, or exiting so edits are never lost when a widget stops rendering.
    pub(crate) fn flush_pending_session_meta_edits(&mut self, ctx: &egui::Context) {
        let win_id = ledger_win_id();
        let mut dirty_ids: Vec<String> = Vec::new();
        for field in ["title", "desc"] {
            let key = win_id.with(("meta_edit_orig", field));
            let Some((orig_id, orig_val)) =
                ctx.data_mut(|d| d.remove_temp::<FieldEditSnapshot>(key))
            else {
                continue;
            };
            let current = self
                .chat
                .sessions_list
                .iter()
                .find(|s| s.id == orig_id)
                .map(|s| {
                    if field == "title" {
                        &s.title
                    } else {
                        &s.description
                    }
                });
            if let Some(cur) = current
                && cur != &orig_val
                && !dirty_ids.contains(&orig_id)
            {
                dirty_ids.push(orig_id);
            }
        }
        for id in dirty_ids {
            self.commit_session_meta_edit(&id);
        }
    }

    /// Reloads `chat.sessions_list` from SQLite (read-only, zero DDL) while preserving in-memory
    /// active-session metadata edits when the DB file does not exist yet (deferred creation).
    pub(crate) fn refresh_sessions_list(&mut self) {
        let db = Path::new(DB_PATH);
        let db_exists = db.exists();
        if let Ok(mut list) = list_sessions(db)
            && !list.is_empty()
        {
            if !db_exists {
                let active_id = self.chat.active_session.id.as_str();
                if let Some(slot) = list.iter_mut().find(|s| s.id == active_id) {
                    *slot = self.chat.active_session.clone();
                } else {
                    list.insert(0, self.chat.active_session.clone());
                }
            }
            self.chat.sessions_list = list;
            self.chat.sort_sessions_list();
        }
    }

    /// Syncs `active_session` stats from `chat.memory` (PMM messages + compressed summary only,
    /// invariant across open/closed editor and workspace states).
    pub(crate) fn sync_active_session_pmm(&mut self, bump_updated_at: bool) -> usize {
        self.chat.sync_active_session_from_memory(bump_updated_at);
        self.chat.active_session.token_count
    }

    fn commit_session_meta_edit(&mut self, id: &str) {
        self.mutate_session_meta(id, true, true, true, |meta| {
            if meta.title.trim().is_empty() {
                meta.title = "Session".to_string();
            }
            true
        });
    }

    fn mutate_session_meta(
        &mut self,
        id: &str,
        bump_updated_at: bool,
        resort: bool,
        cancel_summary: bool,
        mut mutate: impl FnMut(&mut SessionMeta) -> bool,
    ) {
        let Some(meta) = self.chat.sessions_list.iter_mut().find(|s| s.id == id) else {
            return;
        };
        if !mutate(meta) {
            return;
        }
        if bump_updated_at {
            meta.updated_at = now_rfc3339();
        }
        let snap = meta.clone();
        if cancel_summary {
            // Manual title/description commit supersedes any in-flight background summary.
            self.chat.cancel_session_summary(Some(id));
        }
        if snap.id == self.chat.active_session.id {
            self.chat.active_session.title = snap.title.clone();
            self.chat.active_session.description = snap.description.clone();
            self.chat.active_session.tags = snap.tags.clone();
            self.chat.active_session.pinned = snap.pinned;
            if bump_updated_at {
                self.chat.active_session.updated_at = snap.updated_at.clone();
            }
        }
        if let Err(err) = update_session_meta(Path::new(DB_PATH), &snap) {
            self.append_log(&format!("[AI] Failed to update session: {err}"));
        }
        if resort {
            self.chat.sort_sessions_list();
        }
    }

    fn apply_active_session_transition(
        &mut self,
        ctx: &egui::Context,
        win_id: egui::Id,
        next_active: SessionMeta,
        load_pmm: bool,
        err_label: &str,
    ) {
        self.clear_chat_with_ui_flags_mode(ctx, false, false);
        clear_preview_caches(ctx, win_id, None);
        self.chat.active_session = next_active.clone();
        self.chat.selected_session_id = next_active.id.clone();
        self.chat.session_new_tag.clear();
        self.chat.session_confirm_delete = None;
        self.chat.session_summary_error = None;
        if load_pmm {
            if let Err(err) =
                load_pmm_for_session(Path::new(DB_PATH), &next_active.id, &mut self.chat.memory)
            {
                self.append_log(&format!("[AI] Failed to load {err_label} PMM: {err}"));
            } else {
                self.chat.restore_entries_from_memory();
            }
        }
        self.refresh_sessions_list();
    }

    /// Renders the floating **Session Ledger** window toggled from the top-right `Sessions` button
    /// beside `Perf` on `RightTab::Chat`.
    pub(crate) fn render_sessions_window(&mut self, ctx: &egui::Context) {
        if !self.chat.show_sessions_window {
            return;
        }
        let win_id = ledger_win_id();
        let palette = UiPalette::from_app(self);
        let wd = self.config.build.working_directory.trim().to_string();
        let canon_root = cached_canon_root(ctx, win_id, &wd);
        let (is_open, actions) = render_sessions_window_inner(
            ctx,
            &mut self.chat,
            &palette,
            self.config.ai.num_ctx,
            canon_root.as_deref(),
        );
        self.chat.show_sessions_window = is_open;
        if !is_open {
            self.flush_pending_session_meta_edits(ctx);
            clear_on_close_caches(ctx, win_id);
        }
        for act in actions {
            self.apply_session_action(act, ctx, canon_root.as_deref());
        }
    }

    fn apply_session_action(
        &mut self,
        action: SessionAction,
        ctx: &egui::Context,
        canon_root: Option<&Path>,
    ) {
        let db = Path::new(DB_PATH);
        let win_id = ledger_win_id();
        match action {
            SessionAction::Select(id) => {
                self.flush_pending_session_meta_edits(ctx);
                if self.chat.selected_session_id != id {
                    self.chat.session_new_tag.clear();
                }
                self.chat.selected_session_id = id;
                self.chat.session_confirm_delete = None;
            }
            SessionAction::CancelDelete => {
                self.chat.session_confirm_delete = None;
            }
            SessionAction::RequestDelete(id) => {
                self.chat.session_confirm_delete = Some(id);
            }
            SessionAction::CommitMeta(id) => {
                self.commit_session_meta_edit(&id);
            }
            SessionAction::AddTag { id, tag } => {
                self.chat.session_new_tag.clear();
                self.mutate_session_meta(&id, true, true, false, |meta| {
                    try_push_tag(&mut meta.tags, &tag)
                });
            }
            SessionAction::RemoveTag { id, tag } => {
                self.mutate_session_meta(&id, true, true, false, |meta| {
                    let before = meta.tags.len();
                    meta.tags.retain(|t| t != &tag);
                    meta.tags.len() != before
                });
            }
            SessionAction::TogglePin(id) => {
                self.flush_pending_session_meta_edits(ctx);
                self.mutate_session_meta(&id, false, true, false, |meta| {
                    meta.pinned = !meta.pinned;
                    true
                });
            }
            SessionAction::New => {
                if self.chat.is_busy() {
                    return;
                }
                self.flush_pending_session_meta_edits(ctx);
                self.sync_active_session_pmm(false);
                match create_and_activate_session(
                    db,
                    &self.chat.active_session,
                    &self.chat.memory,
                    None,
                ) {
                    Ok(new_meta) => {
                        self.apply_active_session_transition(ctx, win_id, new_meta, false, "new");
                    }
                    Err(err) => self.append_log(&format!("[AI] Failed to create session: {err}")),
                }
            }
            SessionAction::Switch(target_id) => {
                if self.chat.is_busy() || target_id == self.chat.active_session.id {
                    return;
                }
                self.flush_pending_session_meta_edits(ctx);
                self.sync_active_session_pmm(false);
                match switch_active_session(
                    db,
                    &self.chat.active_session,
                    &self.chat.memory,
                    &target_id,
                ) {
                    Ok(target) => {
                        self.apply_active_session_transition(ctx, win_id, target, true, "session");
                    }
                    Err(err) => self.append_log(&format!("[AI] Failed to switch session: {err}")),
                }
            }
            SessionAction::Fork(src_id) => {
                let is_active = src_id == self.chat.active_session.id;
                if is_active && self.chat.is_busy() {
                    return;
                }
                self.flush_pending_session_meta_edits(ctx);
                let Some(mut src_meta) = self
                    .chat
                    .sessions_list
                    .iter()
                    .find(|s| s.id == src_id)
                    .cloned()
                else {
                    return;
                };
                if is_active {
                    self.sync_active_session_pmm(false);
                    src_meta = self.chat.active_session.clone();
                }
                let active_mem = is_active.then_some(&self.chat.memory);
                match fork_session(db, canon_root, &src_meta, active_mem) {
                    Ok((forked, warning)) => {
                        if let Some(msg) = warning {
                            self.append_log(&format!("[AI] {msg}"));
                        }
                        clear_preview_caches(ctx, win_id, Some(&forked.id));
                        self.chat.selected_session_id = forked.id.clone();
                        self.chat.session_new_tag.clear();
                        self.refresh_sessions_list();
                    }
                    Err(err) => self.append_log(&format!("[AI] Failed to fork session: {err}")),
                }
            }
            SessionAction::Summarize(id) => {
                if self.chat.is_busy() || self.chat.summarizing_session_id.is_some() {
                    return;
                }
                self.flush_pending_session_meta_edits(ctx);
                let source = if id == self.chat.active_session.id {
                    let prior_summary = self.chat.memory.compressed_summary().map(str::to_string);
                    let messages = self.chat.memory.uncompressed_messages().to_vec();
                    if messages.is_empty() && prior_summary.is_none() {
                        self.chat.session_summary_error =
                            Some((id, "Session has no messages to summarize.".to_string()));
                        return;
                    }
                    SummarySource::Memory {
                        prior_summary,
                        messages,
                    }
                } else {
                    SummarySource::Db {
                        db_path: db.to_path_buf(),
                    }
                };
                start_session_summary(
                    &mut self.chat,
                    self.config.ai.clone(),
                    id,
                    source,
                    self.tx_ai.clone(),
                    ctx.clone(),
                );
            }
            SessionAction::ExportMd(id) => {
                self.flush_pending_session_meta_edits(ctx);
                let Some(root) = canon_root else {
                    self.append_log(
                        "[AI] Configure a workspace directory before exporting Markdown.",
                    );
                    return;
                };
                let Some(mut meta) = self.chat.sessions_list.iter().find(|s| s.id == id).cloned()
                else {
                    return;
                };
                let active_mem = if id == self.chat.active_session.id {
                    self.sync_active_session_pmm(false);
                    meta = self.chat.active_session.clone();
                    Some(&self.chat.memory)
                } else {
                    None
                };
                match export_session_md(db, root, &meta, active_mem) {
                    Ok(path) => {
                        self.append_log(&format!("[AI] Exported session to {}", path.display()));
                        self.open_markdown_in_general(path);
                    }
                    Err(err) => self.append_log(&format!("[AI] Failed to export session: {err}")),
                }
            }
            SessionAction::ConfirmDelete(id) => {
                let was_active = id == self.chat.active_session.id;
                if was_active && self.chat.is_busy() {
                    return;
                }
                self.flush_pending_session_meta_edits(ctx);
                let was_selected = self.chat.selected_session_id == id;
                self.chat.cancel_session_summary(Some(&id));
                self.chat.session_confirm_delete = None;
                if self
                    .chat
                    .session_summary_error
                    .as_ref()
                    .is_some_and(|(sid, _)| sid == &id)
                {
                    self.chat.session_summary_error = None;
                }
                match delete_session(db, canon_root, &id) {
                    Ok((next_active, warning)) => {
                        if let Some(msg) = warning {
                            self.append_log(&format!("[AI] {msg}"));
                        }
                        if was_active {
                            self.apply_active_session_transition(
                                ctx,
                                win_id,
                                next_active,
                                true,
                                "fallback session",
                            );
                        } else {
                            clear_preview_caches(ctx, win_id, Some(&id));
                            if was_selected {
                                self.chat.selected_session_id = next_active.id;
                                self.chat.session_new_tag.clear();
                            }
                            self.refresh_sessions_list();
                        }
                    }
                    Err(err) => self.append_log(&format!("[AI] Failed to delete session: {err}")),
                }
            }
        }
    }
}

fn render_sessions_window_inner(
    ctx: &egui::Context,
    chat: &mut ChatState,
    palette: &UiPalette,
    num_ctx: usize,
    canon_root: Option<&Path>,
) -> (bool, Vec<SessionAction>) {
    let win_id = ledger_win_id();
    let active_preview = sync_live_active_preview(ctx, win_id, chat);

    let is_busy = chat.is_busy();
    let is_summarizing = chat.summarizing_session_id.is_some();
    let active_id = chat.active_session.id.clone();

    if !chat
        .sessions_list
        .iter()
        .any(|s| s.id == chat.selected_session_id)
    {
        chat.selected_session_id = active_id.clone();
    }

    let mut is_open = chat.show_sessions_window;
    let mut actions: Vec<SessionAction> = Vec::new();

    floating_window(ctx, "Session Ledger")
        .id(win_id)
        .open(&mut is_open)
        .default_width(880.0)
        .default_height(560.0)
        .min_width(820.0)
        .min_height(460.0)
        .show(ctx, |ui| {
            with_window_backdrop(ui, palette.citadel.as_ref(), |ui| {
                let desired = ui.available_size();
                let (body_rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
                if body_rect.width() < 320.0 || body_rect.height() < 180.0 {
                    return;
                }

                let left_w = (body_rect.width() * 0.36).clamp(255.0, 320.0);
                let left_rect = egui::Rect::from_min_max(
                    body_rect.left_top(),
                    egui::pos2(body_rect.left() + left_w, body_rect.bottom()),
                );
                let div_x = left_rect.right() + 10.0;
                ui.painter().line_segment(
                    [
                        egui::pos2(div_x, body_rect.top()),
                        egui::pos2(div_x, body_rect.bottom()),
                    ],
                    egui::Stroke::new(1.0, palette.assistant_border),
                );
                if let Some(c) = palette.citadel {
                    crate::ui::theme::chat::paint_session_ornament(
                        ui.painter(),
                        egui::Rect::from_center_size(
                            egui::pos2(div_x, body_rect.center().y),
                            egui::vec2(8.0, 8.0),
                        ),
                        false,
                        false,
                        SessionOrnament::DividerDiamond,
                        &c,
                    );
                }
                let right_rect = egui::Rect::from_min_max(
                    egui::pos2(div_x + 12.0, body_rect.top()),
                    body_rect.right_bottom(),
                );

                // =====================================================================
                // Left pane: Search + New + [Top: ONE Active] + [Bottom: Other Sessions]
                // =====================================================================
                let mut left_ui = ui.child_ui(left_rect, egui::Layout::top_down(egui::Align::Min));
                left_ui.set_clip_rect(left_rect);
                let search_resp = left_ui.add(
                    egui::TextEdit::singleline(&mut chat.session_search)
                        .desired_width(left_rect.width())
                        .font(egui::FontId::proportional(13.0))
                        .hint_text("Search title, description, #tag…"),
                );
                if let Some(c) = palette.citadel {
                    crate::ui::theme::chat::paint_session_ornament(
                        left_ui.painter(),
                        search_resp.rect,
                        false,
                        false,
                        SessionOrnament::SearchAccent,
                        &c,
                    );
                }
                left_ui.add_space(6.0);
                let new_btn = crate::ui::theme::controls::chamfered_cta_button(
                    &mut left_ui,
                    palette.citadel.as_ref(),
                    "+ New Session",
                    egui::vec2(left_rect.width(), 28.0),
                    !is_busy,
                );
                if new_btn.clicked() {
                    actions.push(SessionAction::New);
                }

                // Top subsection: pinned single active session card only.
                left_ui.add_space(8.0);
                left_ui.label(
                    egui::RichText::new("ACTIVE")
                        .size(10.5)
                        .strong()
                        .color(palette.muted),
                );
                left_ui.add_space(2.0);
                let active_meta = chat
                    .sessions_list
                    .iter()
                    .find(|s| s.id == active_id)
                    .unwrap_or(&chat.active_session);
                let is_active_sel = active_meta.id == chat.selected_session_id;
                if let Some(clicked_id) = draw_session_row(
                    ctx,
                    win_id,
                    &mut left_ui,
                    left_rect.width(),
                    0,
                    active_meta,
                    true,
                    is_active_sel,
                    palette,
                ) {
                    actions.push(SessionAction::Select(clicked_id));
                }

                // Divider + Bottom subsection: virtualized list of non-active sessions.
                left_ui.add_space(8.0);
                let sep_y = left_ui.cursor().top();
                left_ui.painter().line_segment(
                    [
                        egui::pos2(left_rect.left(), sep_y),
                        egui::pos2(left_rect.right(), sep_y),
                    ],
                    egui::Stroke::new(1.0, palette.assistant_border),
                );
                left_ui.add_space(6.0);
                left_ui.label(
                    egui::RichText::new("SESSIONS")
                        .size(10.5)
                        .strong()
                        .color(palette.muted),
                );
                left_ui.add_space(2.0);

                let query_empty = chat.session_search.trim().is_empty();
                let other_indices: Vec<usize> = chat
                    .sessions_list
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.id != active_id && s.matches_query(&chat.session_search))
                    .map(|(idx, _)| idx)
                    .collect();

                let scroll_reserve = left_ui.spacing().scroll.bar_width
                    + left_ui.spacing().scroll.bar_inner_margin
                    + left_ui.spacing().scroll.bar_outer_margin;
                let scroll_area = egui::ScrollArea::vertical()
                    .id_source("sessions_left_list_scroll")
                    .auto_shrink([false, false]);
                if other_indices.is_empty() {
                    scroll_area.show(&mut left_ui, |ui| {
                        ui.add_space(6.0);
                        let empty_msg = if query_empty {
                            "No other sessions yet."
                        } else {
                            "No matching sessions."
                        };
                        ui.label(
                            egui::RichText::new(empty_msg)
                                .size(12.5)
                                .color(palette.muted),
                        );
                    });
                } else {
                    scroll_area.show_rows(
                        &mut left_ui,
                        ROW_HEIGHT + ROW_GAP,
                        other_indices.len(),
                        |ui, row_range| {
                            let row_w = (ui.available_width() - scroll_reserve).max(160.0);
                            for pos in row_range {
                                let sess = &chat.sessions_list[other_indices[pos]];
                                let is_sel = sess.id == chat.selected_session_id;
                                if let Some(clicked_id) = draw_session_row(
                                    ctx,
                                    win_id,
                                    ui,
                                    row_w,
                                    pos + 1,
                                    sess,
                                    false,
                                    is_sel,
                                    palette,
                                ) {
                                    actions.push(SessionAction::Select(clicked_id));
                                }
                                ui.add_space(ROW_GAP);
                            }
                        },
                    );
                }

                // =====================================================================
                // Right pane: Dossier Inspector (Dark tiles / Light unified card) + bottom row
                // =====================================================================
                let sel_id = chat.selected_session_id.clone();
                let Some(idx) = chat.sessions_list.iter().position(|s| s.id == sel_id) else {
                    return;
                };
                let is_sel_active = chat.sessions_list[idx].id == active_id;
                let is_light = palette.citadel.is_some_and(|c| !c.is_dark);
                let sel_has_msgs = if is_sel_active {
                    !chat.memory.is_empty()
                } else {
                    chat.sessions_list[idx].msg_count > 0
                };
                let preview_msgs = if is_sel_active {
                    active_preview
                } else {
                    load_inactive_preview_cached(ctx, win_id, &chat.sessions_list[idx])
                };
                let notes_count =
                    cached_notes_count(ctx, win_id, canon_root, &chat.sessions_list[idx].id);

                let actions_rect = egui::Rect::from_min_max(
                    egui::pos2(right_rect.left(), right_rect.bottom() - ACTIONS_HEIGHT),
                    right_rect.right_bottom(),
                );
                let insp_rect = egui::Rect::from_min_max(
                    right_rect.left_top(),
                    egui::pos2(right_rect.right(), actions_rect.top() - 10.0),
                );

                let sel_id_act = chat.sessions_list[idx].id.clone();
                let sel_pinned = chat.sessions_list[idx].pinned;

                if is_light {
                    render_light_dossier(
                        ctx,
                        win_id,
                        ui,
                        insp_rect,
                        chat,
                        idx,
                        is_sel_active,
                        &preview_msgs,
                        notes_count,
                        num_ctx,
                        palette,
                        &mut actions,
                    );
                } else {
                    render_dark_dossier(
                        ctx,
                        win_id,
                        ui,
                        insp_rect,
                        chat,
                        idx,
                        is_sel_active,
                        &preview_msgs,
                        notes_count,
                        palette,
                        &mut actions,
                    );
                }

                // Unboxed bottom action row pinned strictly to the bottom of the right pane.
                let mut act_ui = ui.child_ui(
                    actions_rect,
                    egui::Layout::left_to_right(egui::Align::Center),
                );
                act_ui.set_clip_rect(actions_rect);
                act_ui.spacing_mut().item_spacing.x = 4.0;

                let can_switch = !is_busy && !is_sel_active;
                let switch_label = if is_sel_active { "Active" } else { "Switch" };
                let switch_btn = crate::ui::theme::controls::chamfered_cta_button(
                    &mut act_ui,
                    palette.citadel.as_ref(),
                    switch_label,
                    egui::vec2(72.0, 26.0),
                    can_switch,
                );
                if switch_btn
                    .on_hover_text(if is_busy {
                        "Wait for active or queued AI requests to finish before switching."
                    } else {
                        "Save the current session and switch to this session."
                    })
                    .clicked()
                {
                    actions.push(SessionAction::Switch(sel_id_act.clone()));
                }
                if act_ui
                    .add_enabled(
                        !(is_busy && is_sel_active),
                        egui::Button::new(egui::RichText::new("Fork").size(12.2)),
                    )
                    .on_hover_text(
                        "Duplicate history + PMM summary with hardlink COW-shared subagent notes.",
                    )
                    .clicked()
                {
                    actions.push(SessionAction::Fork(sel_id_act.clone()));
                }
                let is_sel_summarizing =
                    chat.summarizing_session_id.as_deref() == Some(&sel_id_act);
                let sum_label = if is_sel_summarizing {
                    "Wait…"
                } else {
                    "Summarize"
                };
                if act_ui
                    .add_enabled(
                        !is_busy && !is_summarizing && sel_has_msgs,
                        egui::Button::new(egui::RichText::new(sum_label).size(12.2)),
                    )
                    .on_hover_text(
                        "Generate a 1–2 word title and short abstract via the active LLM.",
                    )
                    .clicked()
                {
                    actions.push(SessionAction::Summarize(sel_id_act.clone()));
                }
                if act_ui
                    .button(
                        egui::RichText::new(if sel_pinned { "Unpin" } else { "Pin" }).size(12.2),
                    )
                    .clicked()
                {
                    actions.push(SessionAction::TogglePin(sel_id_act.clone()));
                }
                if act_ui
                    .button(egui::RichText::new("Export MD").size(12.2))
                    .on_hover_text("Write Markdown export and open in General Panel.")
                    .clicked()
                {
                    actions.push(SessionAction::ExportMd(sel_id_act.clone()));
                }
                act_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let confirming =
                        chat.session_confirm_delete.as_deref() == Some(sel_id_act.as_str());
                    let can_del = !(is_busy && is_sel_active);
                    if confirming {
                        if ui
                            .add(egui::Button::new(
                                egui::RichText::new("Confirm").size(12.2).color(palette.err),
                            ))
                            .on_hover_text(
                                "Permanently delete this session and its note directory.",
                            )
                            .clicked()
                        {
                            actions.push(SessionAction::ConfirmDelete(sel_id_act.clone()));
                        }
                        if ui
                            .button(egui::RichText::new("Cancel").size(12.2))
                            .clicked()
                        {
                            actions.push(SessionAction::CancelDelete);
                        }
                    } else if ui
                        .add_enabled(
                            can_del,
                            egui::Button::new(
                                egui::RichText::new("Delete").size(12.2).color(palette.err),
                            ),
                        )
                        .clicked()
                    {
                        actions.push(SessionAction::RequestDelete(sel_id_act));
                    }
                });
            });
        });

    (is_open, actions)
}

fn draw_tag_chip(
    painter: &egui::Painter,
    rect: egui::Rect,
    label: &str,
    font: egui::FontId,
    is_gold: bool,
    palette: &UiPalette,
) {
    if let Some(c) = palette.citadel {
        crate::ui::theme::chat::paint_session_tag_chip(painter, rect, label, font, is_gold, &c);
    } else {
        painter.rect_stroke(rect, 2.0, egui::Stroke::new(1.0, palette.info));
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            font,
            palette.info,
        );
    }
}

struct StatTileLayout {
    width: f32,
    tile_h: f32,
    gap: f32,
    min_tile_w: f32,
    fallback_rounding: f32,
    fallback_font_size: f32,
}

fn render_stat_tiles_row(
    ui: &mut egui::Ui,
    layout: StatTileLayout,
    sess: &SessionMeta,
    notes_count: usize,
    palette: &UiPalette,
) {
    let age = relative_age_label(&sess.updated_at);
    let tok_label = format!("{} token", format_tokens(sess.token_count));
    let msg_label = if sess.msg_count == 1 {
        "1 message".to_string()
    } else {
        format!("{} messages", sess.msg_count)
    };
    let note_label = if notes_count == 1 {
        "1 note".to_string()
    } else {
        format!("{notes_count} notes")
    };
    let tile_w = ((layout.width - layout.gap * 3.0) / 4.0).max(layout.min_tile_w);
    let (tiles_row, _) = ui.allocate_exact_size(
        egui::vec2(layout.width, layout.tile_h),
        egui::Sense::hover(),
    );
    for (i, val) in [
        tok_label.as_str(),
        age.as_str(),
        msg_label.as_str(),
        note_label.as_str(),
    ]
    .into_iter()
    .enumerate()
    {
        let x0 = tiles_row.left() + (i as f32) * (tile_w + layout.gap);
        let tr = egui::Rect::from_min_size(
            egui::pos2(x0, tiles_row.top()),
            egui::vec2(tile_w, layout.tile_h),
        );
        if let Some(c) = palette.citadel {
            crate::ui::theme::chat::paint_session_stat_tile(ui.painter(), tr, i, val, &c);
        } else {
            ui.painter()
                .rect_filled(tr, layout.fallback_rounding, palette.subtle_bg);
            ui.painter().rect_stroke(
                tr,
                layout.fallback_rounding,
                egui::Stroke::new(1.0, palette.assistant_border),
            );
            ui.painter().text(
                tr.center(),
                egui::Align2::CENTER_CENTER,
                val,
                egui::FontId::proportional(layout.fallback_font_size),
                palette.body,
            );
        }
    }
}

fn render_summary_error_banner(
    ui: &mut egui::Ui,
    space_before: f32,
    sess_id: &str,
    summary_error: Option<&(String, String)>,
    palette: &UiPalette,
) {
    if let Some((err_sid, err)) = summary_error
        && err_sid == sess_id
    {
        ui.add_space(space_before);
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!("Summary failed: {err}"))
                    .size(11.5)
                    .color(palette.err),
            )
            .wrap(true),
        );
    }
}

/// Renders one left-pane session row matching the Dark (Starlit Ribbon) and Light (indexed CAD) styles.
#[allow(clippy::too_many_arguments)]
fn draw_session_row(
    ctx: &egui::Context,
    win_id: egui::Id,
    ui: &mut egui::Ui,
    row_w: f32,
    display_idx: usize,
    sess: &SessionMeta,
    is_active: bool,
    is_selected: bool,
    palette: &UiPalette,
) -> Option<String> {
    let (row_rect, row_resp) =
        ui.allocate_exact_size(egui::vec2(row_w, ROW_HEIGHT), egui::Sense::click());
    let is_light = palette.citadel.is_some_and(|c| !c.is_dark);

    if let Some(c) = palette.citadel {
        crate::ui::theme::chat::paint_session_row_bg(
            ui.painter(),
            row_rect,
            display_idx,
            is_active,
            is_selected,
            sess.pinned,
            &c,
        );
    } else if is_active || is_selected {
        ui.painter()
            .rect_stroke(row_rect, 3.0, egui::Stroke::new(1.0, palette.info));
    }

    let text_clip = row_rect.shrink2(egui::vec2(4.0, 2.0));
    let rp = ui.painter().with_clip_rect(text_clip);

    let (x_pad, title_col, tok_col, age_col) = if let Some(c) = palette.citadel {
        if c.is_dark {
            crate::ui::theme::chat::paint_session_ornament(
                &rp,
                egui::Rect::from_center_size(
                    egui::pos2(row_rect.left() + 15.0, row_rect.top() + 17.0),
                    egui::vec2(10.0, 10.0),
                ),
                is_active,
                sess.pinned,
                SessionOrnament::RowIcon,
                &c,
            );
            let title_c = if is_active {
                c.text_primary
            } else {
                egui::Color32::from_rgb(0xD6, 0xD1, 0xDE)
            };
            let tok_c = if is_active {
                c.line_gold_bright
            } else {
                c.line_gold_primary
            };
            let age_c = if is_active {
                c.accent_success
            } else {
                c.text_muted
            };
            (27.0, title_c, tok_c, age_c)
        } else {
            let title_c = if is_active {
                c.decor_blue_accent
            } else {
                c.text_primary
            };
            let tok_c = if sess.pinned {
                egui::Color32::from_rgb(0xC6, 0x8B, 0x2C)
            } else {
                c.decor_blue_accent
            };
            let age_c = if is_active {
                egui::Color32::from_rgb(0x14, 0xA8, 0x75)
            } else {
                c.text_muted
            };
            (38.0, title_c, tok_c, age_c)
        }
    } else {
        (
            12.0,
            palette.body,
            palette.warn,
            if is_active {
                palette.succ
            } else {
                palette.muted
            },
        )
    };

    let age = relative_age_label(&sess.updated_at);
    let age_font = egui::FontId::monospace(11.0);
    let age_w = ui.fonts(|f| {
        f.layout_no_wrap(age.clone(), age_font.clone(), age_col)
            .size()
            .x
    });
    rp.text(
        egui::pos2(row_rect.right() - 8.0, row_rect.top() + 17.0),
        egui::Align2::RIGHT_CENTER,
        age,
        age_font,
        age_col,
    );

    let title_max_w = (row_rect.width() - x_pad - age_w - 16.0).max(40.0);
    let title_font = egui::FontId::proportional(13.5);
    let title_draw = truncate_to_width_cached(
        ctx,
        win_id,
        ui,
        &sess.id,
        true,
        &sess.title,
        title_font.clone(),
        title_max_w,
    );
    rp.text(
        egui::pos2(row_rect.left() + x_pad, row_rect.top() + 17.0),
        egui::Align2::LEFT_CENTER,
        title_draw,
        title_font,
        title_col,
    );

    let line_max_w = (row_rect.width() - x_pad - 8.0).max(40.0);
    let desc_line = if sess.description.trim().is_empty() {
        "(no description)"
    } else {
        sess.description.as_str()
    };
    let desc_font = egui::FontId::proportional(11.8);
    let desc_draw = truncate_to_width_cached(
        ctx,
        win_id,
        ui,
        &sess.id,
        false,
        desc_line,
        desc_font.clone(),
        line_max_w,
    );
    rp.text(
        egui::pos2(row_rect.left() + x_pad, row_rect.top() + 37.5),
        egui::Align2::LEFT_CENTER,
        desc_draw,
        desc_font,
        palette.muted,
    );

    let tok_str = format!("{} token", format_tokens(sess.token_count));
    let tok_font = egui::FontId::proportional(11.2);
    let tok_w = ui.fonts(|f| {
        f.layout_no_wrap(tok_str.clone(), tok_font.clone(), tok_col)
            .size()
            .x
    });
    let bot_y = row_rect.bottom() - 16.0;
    rp.text(
        egui::pos2(row_rect.left() + x_pad, bot_y),
        egui::Align2::LEFT_CENTER,
        tok_str,
        tok_font,
        tok_col,
    );

    let mut tx = row_rect.left() + x_pad + tok_w + 9.0;
    let tag_font = egui::FontId::proportional(10.8);
    let chip_h = if is_light { 17.0 } else { 18.0 };
    for tg in sess.tags.iter().take(2) {
        let lbl = format!("#{tg}");
        let tw = ui.fonts(|f| {
            f.layout_no_wrap(lbl.clone(), tag_font.clone(), palette.info)
                .size()
                .x
        });
        let chip_w = tw + 12.0;
        if tx + chip_w > row_rect.right() - 6.0 {
            break;
        }
        let chip_rect = egui::Rect::from_min_size(
            egui::pos2(tx, bot_y - chip_h * 0.5),
            egui::vec2(chip_w, chip_h),
        );
        draw_tag_chip(
            &rp,
            chip_rect,
            &lbl,
            tag_font.clone(),
            is_gold_tag(tg),
            palette,
        );
        tx += chip_w + 5.0;
    }

    row_resp.clicked().then(|| sess.id.clone())
}

#[allow(clippy::too_many_arguments)]
fn render_meta_title_edit(
    ctx: &egui::Context,
    win_id: egui::Id,
    ui: &mut egui::Ui,
    chat: &mut ChatState,
    idx: usize,
    sess_id: &str,
    is_sel_active: bool,
    text_color: egui::Color32,
    hint_color: Option<egui::Color32>,
    font_size: f32,
    actions: &mut Vec<SessionAction>,
) {
    let sess = &mut chat.sessions_list[idx];
    let mut hint = egui::RichText::new("Session title");
    if let Some(hc) = hint_color {
        hint = hint.color(hc);
    }
    let resp = ui.add(
        egui::TextEdit::singleline(&mut sess.title)
            .id_source(("sessions_title_edit", sess_id))
            .frame(false)
            .text_color(text_color)
            .font(egui::FontId::proportional(font_size))
            .desired_width(ui.available_width())
            .hint_text(hint),
    );
    if resp.changed() && is_sel_active {
        chat.active_session.title = sess.title.clone();
    }
    if track_meta_edit_commit(ctx, win_id, sess_id, "title", &sess.title, &resp) {
        actions.push(SessionAction::CommitMeta(sess_id.to_string()));
    }
}

#[allow(clippy::too_many_arguments)]
fn render_meta_desc_edit(
    ctx: &egui::Context,
    win_id: egui::Id,
    ui: &mut egui::Ui,
    id_ns: &str,
    chat: &mut ChatState,
    idx: usize,
    sess_id: &str,
    is_sel_active: bool,
    text_color: egui::Color32,
    actions: &mut Vec<SessionAction>,
) {
    let sess = &mut chat.sessions_list[idx];
    let resp =
        render_scrollable_description(ui, (id_ns, sess_id), &mut sess.description, text_color);
    if resp.changed() && is_sel_active {
        chat.active_session.description = sess.description.clone();
    }
    if track_meta_edit_commit(ctx, win_id, sess_id, "desc", &sess.description, &resp) {
        actions.push(SessionAction::CommitMeta(sess_id.to_string()));
    }
}

/// Renders the **Dark Mode (Gilded Bastion)** right inspector.
#[allow(clippy::too_many_arguments)]
fn render_dark_dossier(
    ctx: &egui::Context,
    win_id: egui::Id,
    ui: &mut egui::Ui,
    insp_rect: egui::Rect,
    chat: &mut ChatState,
    idx: usize,
    is_sel_active: bool,
    preview_msgs: &[(String, String)],
    notes_count: usize,
    palette: &UiPalette,
    actions: &mut Vec<SessionAction>,
) {
    let mut insp_ui = ui.child_ui(insp_rect, egui::Layout::top_down(egui::Align::Min));
    insp_ui.set_clip_rect(insp_rect);

    // Tall enough for title (22) + gap (6) + description (54) + gap (8) + wrapped tags (48) + margins (22) = 160 -> 168px.
    let hero_h = 168.0;
    let (hero_rect, _) =
        insp_ui.allocate_exact_size(egui::vec2(insp_rect.width(), hero_h), egui::Sense::hover());
    if let Some(c) = palette.citadel {
        crate::ui::theme::chat::paint_session_dossier_shell(
            insp_ui.painter(),
            hero_rect,
            egui::Rect::NOTHING,
            &c,
        );
    } else {
        insp_ui
            .painter()
            .rect_filled(hero_rect, 3.0, palette.panel_bg);
    }

    let hero_inner = egui::Rect::from_min_max(
        egui::pos2(hero_rect.left() + 14.0, hero_rect.top() + 12.0),
        egui::pos2(hero_rect.right() - 14.0, hero_rect.bottom() - 10.0),
    );
    let mut hero_ui = insp_ui.child_ui(hero_inner, egui::Layout::top_down(egui::Align::Min));
    hero_ui.set_clip_rect(hero_inner);
    let sess_id = chat.sessions_list[idx].id.clone();

    hero_ui.horizontal(|ui| {
        let (icon_rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 22.0), egui::Sense::hover());
        if let Some(c) = palette.citadel {
            crate::ui::theme::chat::paint_session_ornament(
                ui.painter(),
                icon_rect,
                false,
                false,
                SessionOrnament::HeroAstra,
                &c,
            );
        }
        render_meta_title_edit(
            ctx,
            win_id,
            ui,
            chat,
            idx,
            &sess_id,
            is_sel_active,
            palette.body,
            None,
            16.0,
            actions,
        );
    });
    hero_ui.add_space(6.0);
    render_meta_desc_edit(
        ctx,
        win_id,
        &mut hero_ui,
        "sessions_dark_desc_scroll",
        chat,
        idx,
        &sess_id,
        is_sel_active,
        palette.muted,
        actions,
    );
    hero_ui.add_space(8.0);
    render_editable_tags_row(
        &mut hero_ui,
        &sess_id,
        &chat.sessions_list[idx].tags,
        &mut chat.session_new_tag,
        palette,
        actions,
    );

    insp_ui.add_space(10.0);
    render_stat_tiles_row(
        &mut insp_ui,
        StatTileLayout {
            width: insp_rect.width(),
            tile_h: 38.0,
            gap: 8.0,
            min_tile_w: 60.0,
            fallback_rounding: 3.0,
            fallback_font_size: 12.5,
        },
        &chat.sessions_list[idx],
        notes_count,
        palette,
    );
    render_summary_error_banner(
        &mut insp_ui,
        6.0,
        &sess_id,
        chat.session_summary_error.as_ref(),
        palette,
    );

    insp_ui.add_space(12.0);
    insp_ui.label(
        egui::RichText::new("LATEST CONTEXT PREVIEW")
            .size(11.0)
            .strong()
            .color(palette.muted),
    );
    insp_ui.add_space(5.0);
    let prev_rect = insp_ui.available_rect_before_wrap();
    render_preview_box(
        &mut insp_ui,
        prev_rect,
        &sess_id,
        preview_msgs,
        palette,
        false,
    );
}

/// Renders the **Light Mode (Alabaster Citadel W2)** right inspector.
#[allow(clippy::too_many_arguments)]
fn render_light_dossier(
    ctx: &egui::Context,
    win_id: egui::Id,
    ui: &mut egui::Ui,
    insp_rect: egui::Rect,
    chat: &mut ChatState,
    idx: usize,
    is_sel_active: bool,
    preview_msgs: &[(String, String)],
    notes_count: usize,
    num_ctx: usize,
    palette: &UiPalette,
    actions: &mut Vec<SessionAction>,
) {
    let hdr_h = 32.0;
    let hdr_rect =
        egui::Rect::from_min_size(insp_rect.left_top(), egui::vec2(insp_rect.width(), hdr_h));
    if let Some(c) = palette.citadel {
        crate::ui::theme::chat::paint_session_dossier_shell(ui.painter(), insp_rect, hdr_rect, &c);
    } else {
        ui.painter()
            .rect_filled(insp_rect, 2.0, egui::Color32::WHITE);
    }
    let sess_id = chat.sessions_list[idx].id.clone();
    let title_edit_rect = egui::Rect::from_min_max(
        egui::pos2(hdr_rect.left() + 14.0, hdr_rect.top() + 5.0),
        egui::pos2(hdr_rect.right() - 42.0, hdr_rect.bottom() - 5.0),
    );
    let mut hdr_ui = ui.child_ui(
        title_edit_rect,
        egui::Layout::left_to_right(egui::Align::Center),
    );
    hdr_ui.set_clip_rect(title_edit_rect);
    render_meta_title_edit(
        ctx,
        win_id,
        &mut hdr_ui,
        chat,
        idx,
        &sess_id,
        is_sel_active,
        egui::Color32::WHITE,
        Some(egui::Color32::from_rgba_unmultiplied(255, 255, 255, 165)),
        14.5,
        actions,
    );

    let body_rect = egui::Rect::from_min_max(
        egui::pos2(insp_rect.left() + 16.0, hdr_rect.bottom() + 12.0),
        egui::pos2(insp_rect.right() - 16.0, insp_rect.bottom() - 14.0),
    );
    let mut body_ui = ui.child_ui(body_rect, egui::Layout::top_down(egui::Align::Min));
    body_ui.set_clip_rect(body_rect);

    body_ui.label(
        egui::RichText::new("DESCRIPTION")
            .size(10.5)
            .strong()
            .color(palette.muted),
    );
    body_ui.add_space(3.0);
    render_meta_desc_edit(
        ctx,
        win_id,
        &mut body_ui,
        "sessions_light_desc_scroll",
        chat,
        idx,
        &sess_id,
        is_sel_active,
        palette.body,
        actions,
    );
    body_ui.add_space(6.0);
    body_ui.horizontal_top(|ui| {
        let (lbl_rect, _) = ui.allocate_exact_size(egui::vec2(38.0, 22.0), egui::Sense::hover());
        ui.painter().text(
            egui::pos2(lbl_rect.left(), lbl_rect.center().y),
            egui::Align2::LEFT_CENTER,
            "TAGS",
            egui::FontId::proportional(10.5),
            palette.muted,
        );
        let rem_w = ui.available_width().max(80.0);
        ui.allocate_ui_with_layout(
            egui::vec2(rem_w, 22.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                render_editable_tags_row(
                    ui,
                    &sess_id,
                    &chat.sessions_list[idx].tags,
                    &mut chat.session_new_tag,
                    palette,
                    actions,
                );
            },
        );
    });

    body_ui.add_space(10.0);
    let div_y = body_ui.cursor().top();
    body_ui.painter().line_segment(
        [
            egui::pos2(body_rect.left(), div_y),
            egui::pos2(body_rect.right(), div_y),
        ],
        egui::Stroke::new(1.0, palette.assistant_border),
    );
    body_ui.add_space(10.0);

    render_stat_tiles_row(
        &mut body_ui,
        StatTileLayout {
            width: body_rect.width(),
            tile_h: 34.0,
            gap: 6.0,
            min_tile_w: 58.0,
            fallback_rounding: 2.0,
            fallback_font_size: 12.2,
        },
        &chat.sessions_list[idx],
        notes_count,
        palette,
    );

    if let Some(c) = palette.citadel {
        body_ui.add_space(6.0);
        let (bar_rect, _) =
            body_ui.allocate_exact_size(egui::vec2(body_rect.width(), 6.0), egui::Sense::hover());
        let budget = (num_ctx.max(4096)) as f32;
        crate::ui::theme::chat::paint_session_ornament(
            body_ui.painter(),
            bar_rect,
            false,
            false,
            SessionOrnament::TokenMeter((chat.sessions_list[idx].token_count as f32) / budget),
            &c,
        );
    }

    render_summary_error_banner(
        &mut body_ui,
        4.0,
        &sess_id,
        chat.session_summary_error.as_ref(),
        palette,
    );

    body_ui.add_space(10.0);
    let prev_rect = body_ui.available_rect_before_wrap();
    render_preview_box(
        &mut body_ui,
        prev_rect,
        &sess_id,
        preview_msgs,
        palette,
        true,
    );
}

/// Renders a bounded, vertically scrollable multiline session description so long abstracts
/// never squeeze tags, stat tiles, or the preview box in either theme.
fn render_scrollable_description(
    ui: &mut egui::Ui,
    id_source: (&str, &str),
    description: &mut String,
    text_color: egui::Color32,
) -> egui::Response {
    let desc_max_h = 54.0;
    let scroll_reserve = ui.spacing().scroll.bar_width
        + ui.spacing().scroll.bar_inner_margin
        + ui.spacing().scroll.bar_outer_margin;
    let desc_w = (ui.available_width() - scroll_reserve).max(120.0);
    egui::ScrollArea::vertical()
        .id_source(id_source)
        .auto_shrink([false, false])
        .max_height(desc_max_h)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(description)
                    .frame(false)
                    .text_color(text_color)
                    .font(egui::FontId::proportional(12.5))
                    .desired_rows(2)
                    .desired_width(desc_w)
                    .hint_text("Short description / abstract…"),
            )
        })
        .inner
}

/// Renders removable preview-matched bordered tag chips plus the `+ tag` input chip.
fn render_editable_tags_row(
    ui: &mut egui::Ui,
    sess_id: &str,
    tags: &[String],
    new_tag: &mut String,
    palette: &UiPalette,
    actions: &mut Vec<SessionAction>,
) {
    let font = egui::FontId::proportional(11.5);
    let chip_h = 22.0;
    egui::ScrollArea::vertical()
        .id_source(("sessions_tags_scroll", sess_id))
        .auto_shrink([false, true])
        .max_height(48.0)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                for tg in tags {
                    let lbl = format!("#{tg}");
                    let tw = ui.fonts(|f| {
                        f.layout_no_wrap(lbl.clone(), font.clone(), palette.info)
                            .size()
                            .x
                    });
                    let (chip_rect, resp) =
                        ui.allocate_exact_size(egui::vec2(tw + 14.0, chip_h), egui::Sense::click());
                    draw_tag_chip(
                        ui.painter(),
                        chip_rect,
                        &lbl,
                        font.clone(),
                        is_gold_tag(tg),
                        palette,
                    );
                    if resp.on_hover_text("Click to remove tag").clicked() {
                        actions.push(SessionAction::RemoveTag {
                            id: sess_id.to_string(),
                            tag: tg.clone(),
                        });
                    }
                }
                let (add_rect, _) =
                    ui.allocate_exact_size(egui::vec2(64.0, chip_h), egui::Sense::hover());
                if let Some(c) = palette.citadel {
                    crate::ui::theme::chat::paint_session_add_tag_outline(
                        ui.painter(),
                        add_rect,
                        &c,
                    );
                } else {
                    ui.painter().rect_stroke(
                        add_rect,
                        2.0,
                        egui::Stroke::new(1.0, palette.assistant_border),
                    );
                }
                let add_inner = egui::Rect::from_min_max(
                    egui::pos2(add_rect.left() + 6.0, add_rect.top() + 2.0),
                    egui::pos2(add_rect.right() - 4.0, add_rect.bottom() - 2.0),
                );
                let mut add_ui =
                    ui.child_ui(add_inner, egui::Layout::left_to_right(egui::Align::Center));
                add_ui.set_clip_rect(add_inner);
                let tag_edit = add_ui.add(
                    egui::TextEdit::singleline(new_tag)
                        .frame(false)
                        .margin(egui::Margin::same(0.0))
                        .font(egui::FontId::proportional(11.5))
                        .desired_width(add_ui.available_width())
                        .hint_text("+ tag"),
                );
                if tag_edit.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !new_tag.trim().is_empty()
                {
                    actions.push(SessionAction::AddTag {
                        id: sess_id.to_string(),
                        tag: new_tag.trim().to_string(),
                    });
                }
            });
        });
}

/// Loads up to [`PREVIEW_MAX_MESSAGES`] tail non-empty `(role, text)` snippets for an inactive
/// session using a tail-only, thinking-free SQLite query cached per `(id, msg_count, updated_at)`.
fn load_inactive_preview_cached(
    ctx: &egui::Context,
    win_id: egui::Id,
    sess: &SessionMeta,
) -> PreviewItems {
    let cache_id = win_id.with("inactive_preview_cache");
    if let Some((cid, ccount, cupd, cached)) =
        ctx.data(|d| d.get_temp::<InactivePreviewCache>(cache_id))
        && cid == sess.id
        && ccount == sess.msg_count
        && cupd == sess.updated_at
    {
        return cached;
    }

    let mut items: Vec<(String, String)> =
        load_session_preview_messages(Path::new(DB_PATH), &sess.id, PREVIEW_MAX_MESSAGES)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(role, content)| {
                let trimmed = content.trim();
                (!trimmed.is_empty()).then(|| (role, normalize_preview_text(trimmed)))
            })
            .collect();
    if items.is_empty() {
        if !sess.preview_user.is_empty() {
            items.push(("user".to_string(), sess.preview_user.clone()));
        }
        if !sess.preview_assistant.is_empty() {
            items.push(("assistant".to_string(), sess.preview_assistant.clone()));
        }
    }
    let arc_items = Arc::new(items);
    ctx.data_mut(|d| {
        d.insert_temp(
            cache_id,
            (
                sess.id.clone(),
                sess.msg_count,
                sess.updated_at.clone(),
                Arc::clone(&arc_items),
            ),
        );
    });
    arc_items
}

fn render_preview_box(
    parent: &mut egui::Ui,
    prev_rect: egui::Rect,
    sess_id: &str,
    preview_msgs: &[(String, String)],
    palette: &UiPalette,
    show_heading_inside: bool,
) {
    if prev_rect.height() < 48.0 {
        return;
    }
    if let Some(c) = palette.citadel {
        crate::ui::theme::chat::paint_session_preview_card_bg(parent.painter(), prev_rect, &c);
    } else {
        parent
            .painter()
            .rect_filled(prev_rect, 3.0, palette.panel_bg);
    }
    let inner = prev_rect.shrink2(egui::vec2(12.0, 10.0));
    let mut top_y = inner.top();
    if show_heading_inside {
        parent.painter().text(
            egui::pos2(inner.left(), top_y + 7.0),
            egui::Align2::LEFT_CENTER,
            "LATEST CONTEXT PREVIEW",
            egui::FontId::proportional(11.0),
            palette.muted,
        );
        top_y += 20.0;
    }
    let scroll_rect =
        egui::Rect::from_min_max(egui::pos2(inner.left(), top_y), inner.right_bottom());

    let mut scroll_ui = parent.child_ui(scroll_rect, egui::Layout::top_down(egui::Align::Min));
    scroll_ui.set_clip_rect(scroll_rect);
    egui::ScrollArea::vertical()
        .id_source(("sessions_preview_scroll", sess_id))
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(&mut scroll_ui, |ui| {
            if preview_msgs.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "(Empty session — send a message in Chat to populate.)",
                        )
                        .size(12.5)
                        .color(palette.muted),
                    )
                    .wrap(true),
                );
                return;
            }
            let sep_col = egui::Color32::from_rgba_unmultiplied(
                palette.assistant_border.r(),
                palette.assistant_border.g(),
                palette.assistant_border.b(),
                110,
            );
            for (i, (role, text)) in preview_msgs.iter().enumerate() {
                if i > 0 {
                    ui.add_space(5.0);
                    let y = ui.cursor().top();
                    ui.painter().line_segment(
                        [
                            egui::pos2(scroll_rect.left(), y),
                            egui::pos2(scroll_rect.right() - 8.0, y),
                        ],
                        egui::Stroke::new(1.0, sep_col),
                    );
                    ui.add_space(5.0);
                }
                let is_user = role == "user";
                let (role_lbl, role_col, body_col) = if is_user {
                    ("You", palette.info, palette.body)
                } else if role == "assistant" {
                    ("AI", palette.succ, palette.body)
                } else {
                    (role.as_str(), palette.muted, palette.muted)
                };
                ui.label(
                    egui::RichText::new(role_lbl)
                        .size(11.2)
                        .strong()
                        .color(role_col),
                );
                ui.add(
                    egui::Label::new(egui::RichText::new(text).size(12.5).color(body_col))
                        .wrap(true),
                );
            }
        });
}

/// Cached wrapper around [`truncate_to_width`] avoiding repeated binary-search text layouts on
/// steady-state 60 Hz redraws.
#[allow(clippy::too_many_arguments)]
fn truncate_to_width_cached(
    ctx: &egui::Context,
    win_id: egui::Id,
    ui: &egui::Ui,
    sess_id: &str,
    is_title: bool,
    text: &str,
    font_id: egui::FontId,
    max_width: f32,
) -> String {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    let key = (
        sess_id.to_string(),
        is_title,
        hasher.finish(),
        max_width.round().max(0.0) as u32,
    );
    let cache_id = win_id.with("truncate_cache");
    if let Some(hit) = ctx.data(|d| {
        d.get_temp::<TruncateCache>(cache_id)
            .and_then(|map| map.get(&key).cloned())
    }) {
        return hit;
    }
    let computed = truncate_to_width(ui, text, font_id, max_width);
    ctx.data_mut(|d| {
        let mut map = d.get_temp::<TruncateCache>(cache_id).unwrap_or_default();
        if map.len() >= TRUNCATE_CACHE_MAX {
            map.clear();
        }
        map.insert(key, computed.clone());
        d.insert_temp(cache_id, map);
    });
    computed
}

/// Flattens whitespace up to a bounded window and truncates `text` to fit within `max_width`
/// using `font_id`, appending `…` when trimmed (no `Vec<&str>` or `Vec<usize>` allocations).
fn truncate_to_width(ui: &egui::Ui, text: &str, font_id: egui::FontId, max_width: f32) -> String {
    // 256 chars comfortably exceeds any single-line left-pane row width without allocating huge strings.
    let mut flat = crate::utils::collapse_ws_truncate_chars(text, 256);
    let already_trimmed = flat.ends_with('…');
    if already_trimmed {
        flat.pop();
    }
    let measure = |s: &str| {
        ui.fonts(|f| {
            f.layout_no_wrap(s.to_string(), font_id.clone(), egui::Color32::WHITE)
                .size()
                .x
        })
    };
    if !already_trimmed && measure(&flat) <= max_width {
        return flat;
    }
    if already_trimmed {
        let mut probe = flat.clone();
        probe.push('…');
        if measure(&probe) <= max_width {
            return probe;
        }
    }
    let mut lo = 0usize;
    let mut hi = flat.len();
    let mut best = 0usize;
    let mut cand = String::with_capacity(flat.len() + 3);
    while lo <= hi {
        let mut mid = lo + (hi - lo) / 2;
        while mid > lo && !flat.is_char_boundary(mid) {
            mid -= 1;
        }
        cand.clear();
        cand.push_str(&flat[..mid]);
        cand.push('…');
        if measure(&cand) <= max_width {
            best = mid;
            if mid == flat.len() {
                break;
            }
            let step = flat[mid..].chars().next().map_or(1, char::len_utf8);
            lo = mid + step;
        } else {
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        }
    }
    let mut out = flat[..best].trim_end().to_string();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CitadelTheme;
    use crate::ui::theme::ResolvedCitadel;

    fn test_palette(is_dark: bool) -> UiPalette {
        let cfg = if is_dark {
            CitadelTheme::gilded_bastion()
        } else {
            CitadelTheme::alabaster_citadel()
        };
        let c = ResolvedCitadel::from_config_with_mode(&cfg, is_dark);
        UiPalette {
            body: c.text_primary,
            muted: c.text_secondary,
            user_bubble_bg: c.chat_user_bg,
            user_bubble_border: c.decor_blue_line,
            assistant_bg: c.chat_assistant_bg,
            assistant_border: c.line_gold_dim,
            panel_bg: c.sidebar_grad[0],
            subtle_bg: c.input_bg,
            err: egui::Color32::from_rgb(0xDE, 0x72, 0x88),
            succ: c.accent_success,
            info: c.decor_blue_accent,
            warn: c.line_gold_bright,
            citadel: Some(c),
        }
    }

    fn click_at(
        ctx: &egui::Context,
        chat: &mut ChatState,
        palette: &UiPalette,
        pos: egui::Pos2,
    ) -> (bool, Vec<SessionAction>) {
        let base_raw = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        let mut r1 = base_raw();
        r1.events.push(egui::Event::PointerMoved(pos));
        let _ = ctx.run(r1, |c| {
            render_sessions_window_inner(c, chat, palette, 32768, None);
        });

        let mut r2 = base_raw();
        r2.events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        let _ = ctx.run(r2, |c| {
            render_sessions_window_inner(c, chat, palette, 32768, None);
        });

        let mut r3 = base_raw();
        r3.events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut res = (true, Vec::new());
        let _ = ctx.run(r3, |c| {
            res = render_sessions_window_inner(c, chat, palette, 32768, None);
        });
        res
    }

    #[test]
    fn sessions_window_uses_common_frame_live_preview_and_content_tokens() {
        for is_dark in [true, false] {
            let mut chat = ChatState::default();
            chat.show_sessions_window = true;
            chat.active_session.tags = vec!["intro".to_string(), "polish".to_string()];
            let mut other = SessionMeta::new_empty("s2", "Related Work", false);
            other.pinned = true;
            other.tags = vec!["lit-rev".to_string(), "pinned".to_string()];
            chat.sessions_list.push(other);

            let palette = test_palette(is_dark);
            let ctx = egui::Context::default();
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run(raw.clone(), |c| {
                render_sessions_window_inner(c, &mut chat, &palette, 32768, None);
            });
            chat.memory
                .push_turn("Live question?".to_string(), "Live answer!".to_string());
            let _ = ctx.run(raw.clone(), |c| {
                render_sessions_window_inner(c, &mut chat, &palette, 32768, None);
            });
            assert_eq!(chat.active_session.preview_user, "Live question?");
            assert_eq!(chat.active_session.preview_assistant, "Live answer!");
            assert_eq!(chat.active_session.msg_count, 2);
            assert_eq!(
                chat.active_session.token_count,
                chat.memory.content_tokens()
            );

            let win_rect = ctx
                .memory(|m| m.area_rect(ledger_win_id()))
                .expect("session ledger area rect");
            assert!(
                win_rect.width() >= 820.0 && win_rect.width() <= 960.0,
                "unexpected width {:?} (is_dark={is_dark})",
                win_rect.width()
            );

            // Standard `floating_window` title bar close button sits in the top-right corner.
            let close_pos = egui::pos2(win_rect.right() - 14.0, win_rect.top() + 14.0);
            let (still_open, _) = click_at(&ctx, &mut chat, &palette, close_pos);
            assert!(
                !still_open,
                "Common title bar [×] click did not close Session Ledger (is_dark={is_dark})"
            );
        }
    }

    #[test]
    fn sync_live_active_preview_ignores_compression_for_updated_at_and_tracks_same_len_edits() {
        let mut chat = ChatState::default();
        let old_ts = "2020-01-01T00:00:00.000000000Z".to_string();
        chat.active_session.updated_at = old_ts.clone();
        chat.sessions_list[0].updated_at = old_ts.clone();
        chat.memory.push_turn("hello".into(), "world".into());

        let ctx = egui::Context::default();
        let win_id = ledger_win_id();
        let p1 = sync_live_active_preview(&ctx, win_id, &mut chat);
        assert_eq!(chat.active_session.updated_at, old_ts);
        assert_eq!(p1[0].1, "hello");

        // Compressing or resetting compression must NOT bump `updated_at`.
        chat.memory
            .set_compression("Short summary.".into(), 2, "hybrid-llm");
        let _ = sync_live_active_preview(&ctx, win_id, &mut chat);
        assert_eq!(chat.active_session.updated_at, old_ts);
        assert_eq!(
            chat.active_session.token_count,
            chat.memory.content_tokens()
        );

        // Replacing with same-length text bumps `content_generation` so preview and timestamp update.
        chat.memory.clear();
        chat.memory.push_turn("abcde".into(), "12345".into());
        let p2 = sync_live_active_preview(&ctx, win_id, &mut chat);
        assert_eq!(p2[0].1, "abcde");
        assert_ne!(chat.active_session.updated_at, old_ts);
    }

    #[test]
    fn notes_count_cache_keys_on_canon_root_and_invalidates_cleanly() {
        let tmp_a = tempfile::tempdir().unwrap();
        let tmp_b = tempfile::tempdir().unwrap();
        let root_a = fs::canonicalize(tmp_a.path()).unwrap();
        let root_b = fs::canonicalize(tmp_b.path()).unwrap();
        let meta_a = root_a.join(".ccslips/sessions/main");
        fs::create_dir_all(&meta_a).unwrap();
        fs::write(
            meta_a.join("META_AGENT_NOTE.md"),
            "## Session Tasks\n\n### Task `T1` (now)\n- Subagents:\n  - `S1` (`a`, role: `r`) | Status: `Done` | Lines: `1` | Bytes: `1` | File: `subagents/T1.md`\n    - Summary: ok\n",
        )
        .unwrap();

        let ctx = egui::Context::default();
        let win_id = ledger_win_id();
        assert_eq!(cached_notes_count(&ctx, win_id, Some(&root_a), "main"), 1);
        assert_eq!(cached_notes_count(&ctx, win_id, Some(&root_b), "main"), 0);

        invalidate_notes_count_cache(&ctx);
        fs::write(
            meta_a.join("META_AGENT_NOTE.md"),
            "## Session Tasks\n(none)\n",
        )
        .unwrap();
        assert_eq!(cached_notes_count(&ctx, win_id, Some(&root_a), "main"), 0);
    }

    #[test]
    fn sync_active_session_from_memory_preserves_unblurred_title_and_desc() {
        let mut chat = ChatState::default();
        chat.sessions_list[0].title = "Edited Title".into();
        chat.sessions_list[0].description = "Edited Desc".into();
        chat.memory.push_turn("q".into(), "a".into());
        chat.sync_active_session_from_memory(false);
        assert_eq!(chat.sessions_list[0].title, "Edited Title");
        assert_eq!(chat.sessions_list[0].description, "Edited Desc");
        assert_eq!(chat.sessions_list[0].msg_count, 2);
        assert_eq!(
            chat.sessions_list[0].token_count,
            chat.memory.content_tokens()
        );
    }
}
