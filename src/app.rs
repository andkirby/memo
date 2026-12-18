use crate::deep::{GroupDeep, GroupKey, ProcessDeep};
use crate::group::{AppGroup, GroupMode};
use crate::scanner::{ProcessMemory, SystemMemory};
use crate::termination::ProcessIdentity;
use ratatui::layout::Rect;
use ratatui::widgets::TableState;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io;
use std::time::{Duration, Instant};

/// Two clicks on the same spot within this window count as a double-click.
const DOUBLE_CLICK_MS: u64 = 400;

/// What a left-click asks the caller to do after App updated its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickAction {
    /// Selection moved to the clicked row; nothing further to do.
    Select,
    /// Double-click on a group header — expansion was toggled.
    ToggleExpand,
    /// Double-click on a process row — open the detail popup.
    OpenDetail,
}

// ─── Visual row mapping ────────────────────────────────────────────

/// Maps a visual table row index to its identity: (group name, Some(pid))
/// for a process row or (group name, None) for a group header. Group names
/// are unique keys; positions shift whenever groups re-sort or expansion
/// changes — identities do not.
#[derive(Default)]
pub struct RowMap {
    pub entries: Vec<(String, Option<i32>)>,
}

impl RowMap {
    pub fn new() -> Self {
        Self::default()
    }
}

// ─── Sort ───────────────────────────────────────────────────────────────────

/// `Physical` sorts by RSS. `Footprint` (CLI `--sort total`) and
/// `CompressedOrSwapped` sort by Apple footprint values; rows without a value
/// (pending or unavailable) come last in either direction. Partial groups
/// sort by their lower bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Physical,
    CompressedOrSwapped,
    Footprint,
}

fn directed(order: Ordering, descending: bool) -> Ordering {
    if descending { order.reverse() } else { order }
}

fn known_first(a: Option<u64>, b: Option<u64>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => directed(a.cmp(&b), descending),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

impl SortColumn {
    pub fn compare_groups(self, a: &AppGroup, b: &AppGroup, descending: bool) -> Ordering {
        match self {
            Self::Name => directed(a.name.cmp(&b.name), descending),
            Self::Physical => directed(a.total_rss.cmp(&b.total_rss), descending),
            Self::CompressedOrSwapped => known_first(
                a.compressed_or_swapped(),
                b.compressed_or_swapped(),
                descending,
            ),
            Self::Footprint => known_first(a.footprint(), b.footprint(), descending),
        }
        // Equal or missing values (e.g. before the deep scan ends) keep RSS order.
        .then_with(|| b.total_rss.cmp(&a.total_rss))
        .then_with(|| a.name.cmp(&b.name))
    }

    pub fn compare_processes(
        self,
        a: &ProcessMemory,
        b: &ProcessMemory,
        descending: bool,
    ) -> Ordering {
        match self {
            Self::Name => directed(a.name.cmp(&b.name), descending),
            Self::Physical => directed(a.rss.cmp(&b.rss), descending),
            Self::CompressedOrSwapped => known_first(
                a.compressed_or_swapped(),
                b.compressed_or_swapped(),
                descending,
            ),
            Self::Footprint => known_first(a.footprint(), b.footprint(), descending),
        }
        .then_with(|| b.rss.cmp(&a.rss))
    }
}

// ─── View mode ──────────────────────────────────────────────────────────────
// ViewMode { Overview, Ps } removed — see ADR 0001. The TUI's old Tab toggle
// only relabelled the title; both modes rendered app-grouped data. Replaced by
// GroupMode { App, Project } which actually changes the grouping key.

// ─── Process detail (for popup) ────────────────────────────────────────────

pub struct ProcessDetail {
    pub pid: i32,
    pub name: String,
    pub cmd: Vec<String>,
    pub exe: String,
    pub cwd: String,
    pub status: String,
    pub start_time: u64,
    pub cpu_usage: f32,
    // Memory — from the scan, not re-fetched. `deep` follows later results.
    pub rss: u64,
    pub deep: ProcessDeep,
    pub parent_pid: Option<i32>,
    pub parent_cmd: Option<String>,
}

pub struct TerminationTarget {
    pub name: String,
    identity: ProcessIdentity,
}

impl TerminationTarget {
    pub fn pid(&self) -> i32 {
        self.identity.pid()
    }
}

// ─── App state ──────────────────────────────────────────────────────────────

pub struct App {
    pub should_quit: bool,
    pub group_mode: GroupMode,
    pub system_memory: Option<SystemMemory>,
    pub groups: Vec<AppGroup>,
    pub all_processes: Vec<ProcessMemory>,
    pub group_state: TableState,
    pub proc_state: TableState,
    pub expanded_group: Option<String>,
    /// Identity of the highlighted row: (group name, Some(pid) | None).
    pub selected_key: Option<(String, Option<i32>)>,
    pub row_map: RowMap,
    pub table_area: Rect,
    pub sort_column: SortColumn,
    pub sort_desc: bool,
    pub last_click: Option<(u16, u16, Instant, usize)>,
    pub is_loading: bool,
    /// Identifies the current scan; events from older scans are ignored.
    pub scan_id: u64,
    /// Footprint calls finished / planned in the current phase.
    pub deep_scan_progress: Option<DeepProgress>,
    /// Group measurements of the current scan, by PID set.
    pub group_measurements: HashMap<GroupKey, GroupDeep>,
    /// True once every planned footprint call of the scan has finished.
    pub deep_settled: bool,
    pub status_message: Option<String>,
    pub pending_termination: Option<TerminationTarget>,
    pub termination_status: Option<String>,
    pub detail_view_open: bool,
    pub current_detail: Option<ProcessDetail>,
    pub popup_area: Option<Rect>, // Some while the detail popup is on screen
    pub spinner_idx: usize,
    /// Sum of RSS over all processes; shared pages count once per process.
    pub total_phys: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeepProgress {
    pub phase: DeepPhase,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeepPhase {
    Processes,
    Groups,
}

impl App {
    pub fn new() -> Self {
        Self {
            should_quit: false,
            group_mode: GroupMode::Project,
            system_memory: None,
            groups: Vec::new(),
            all_processes: Vec::new(),
            group_state: TableState::default(),
            proc_state: TableState::default(),
            expanded_group: None,
            selected_key: None,
            row_map: RowMap::new(),
            table_area: Rect::default(),
            sort_column: SortColumn::Footprint,
            sort_desc: true,
            last_click: None,
            is_loading: false,
            scan_id: 0,
            deep_scan_progress: None,
            group_measurements: HashMap::new(),
            deep_settled: false,
            status_message: None,
            pending_termination: None,
            termination_status: None,
            detail_view_open: false,
            current_detail: None,
            popup_area: None,
            spinner_idx: 0,
            total_phys: 0,
        }
    }

    pub fn quit(&mut self) {
        self.should_quit = true;
    }

    pub fn on_tick(&mut self) {
        self.spinner_idx = self.spinner_idx.wrapping_add(1);
    }

    // ─── Navigation ─────────────────────────────────────────────────────

    pub fn next_group(&mut self) {
        let len = self.row_map.entries.len();
        if len == 0 {
            return;
        }
        let i = match self.group_state.selected() {
            Some(i) => (i + 1) % len,
            None => 0,
        };
        self.group_state.select(Some(i));
        self.sync_from_visual(i);
    }

    pub fn prev_group(&mut self) {
        let len = self.row_map.entries.len();
        if len == 0 {
            return;
        }
        let i = match self.group_state.selected() {
            Some(i) => {
                if i == 0 {
                    len - 1
                } else {
                    i - 1
                }
            }
            None => 0,
        };
        self.group_state.select(Some(i));
        self.sync_from_visual(i);
    }

    fn sync_from_visual(&mut self, visual_idx: usize) {
        if let Some((name, pid)) = self.row_map.entries.get(visual_idx).cloned() {
            self.selected_key = Some((name.clone(), pid));
            match pid {
                Some(pid) => {
                    if self.expanded_group.as_deref() != Some(name.as_str())
                        && let Some(gi) = self.groups.iter().position(|g| g.name == name)
                        && let Some(pi) =
                            self.groups[gi].processes.iter().position(|p| p.pid == pid)
                    {
                        self.proc_state.select(Some(pi));
                    }
                }
                None => {
                    self.proc_state.select(None);
                }
            }
        }
    }

    pub fn selected_process(&self) -> Option<(String, Option<i32>)> {
        let visual_idx = self.group_state.selected()?;
        self.row_map.entries.get(visual_idx).cloned()
    }

    /// Resolve the selected identity to current positions
    /// (group_index, Option<proc_index>). Positions shift on re-sort;
    /// identities do not.
    pub fn selected_location(&self) -> Option<(usize, Option<usize>)> {
        let (name, pid) = self.selected_key.as_ref()?;
        let gi = self.groups.iter().position(|g| &g.name == name)?;
        let pi = pid.and_then(|pid| self.groups[gi].processes.iter().position(|p| p.pid == pid));
        Some((gi, pi))
    }

    /// Re-position the visual selection on the selected identity's row after
    /// the row list was rebuilt (re-sort, expansion change, scan refresh).
    /// Falls back to the current index when the identity no longer exists.
    pub fn resync_selection(&mut self) {
        if let Some((name, pid)) = &self.selected_key
            && let Some(idx) = self
                .row_map
                .entries
                .iter()
                .position(|e| &e.0 == name && e.1 == *pid)
        {
            self.group_state.select(Some(idx));
        }
    }

    pub fn toggle_expand(&mut self) {
        if let Some((name, _pid)) = self.selected_process() {
            if self.expanded_group.as_deref() == Some(name.as_str()) {
                self.expanded_group = None;
                self.proc_state.select(None);
            } else {
                self.expanded_group = Some(name);
                self.proc_state.select(Some(0));
            }
        }
    }

    // ─── Group mode ────────────────────────────────────────────────────

    /// Toggle App ↔ Project grouping and regroup from scanned data.
    pub fn cycle_group(&mut self) {
        self.group_mode = match self.group_mode {
            GroupMode::Project => GroupMode::App,
            GroupMode::App => GroupMode::Project,
        };
        let procs = self.all_processes.clone();
        self.recalculate_from(&procs);
        self.expanded_group = None;
        self.proc_state.select(None);
        if !self.groups.is_empty() {
            self.group_state.select(Some(0));
        }
    }

    // ─── Sort ───────────────────────────────────────────────────────────

    pub fn sort_groups(&mut self) {
        self.groups
            .sort_by(|a, b| self.sort_column.compare_groups(a, b, self.sort_desc));
        for g in &mut self.groups {
            Self::sort_children(&mut g.processes, &self.sort_column, self.sort_desc);
        }
    }

    // ─── Data updates ──────────────────────────────────────────────────

    /// Children share the parent view's active sort key; equal keys tie-break by
    /// ascending pid so ordering is deterministic across refreshes.
    fn sort_children(procs: &mut [ProcessMemory], col: &SortColumn, desc: bool) {
        procs.sort_by(|a, b| {
            col.compare_processes(a, b, desc)
                .then_with(|| a.pid.cmp(&b.pid))
        });
    }

    pub fn set_system_memory(&mut self, mem: SystemMemory) {
        self.system_memory = Some(mem);
    }

    pub fn set_processes(&mut self, processes: Vec<ProcessMemory>) {
        self.recalculate_from(&processes);
        self.all_processes = processes;
        if self.group_state.selected().is_none() && !self.groups.is_empty() {
            self.group_state.select(Some(0));
        }
    }

    pub fn recalculate_from(&mut self, processes: &[ProcessMemory]) {
        self.total_phys = processes.iter().map(|p| p.rss).sum();
        self.groups = crate::group::group_processes(processes, self.group_mode);
        self.resolve_group_deep();
        self.sort_groups();
    }

    fn resolve_group_deep(&mut self) {
        for g in &mut self.groups {
            g.resolve_deep(&self.group_measurements, self.deep_settled);
        }
    }

    // ─── Scan lifecycle ────────────────────────────────────────────────

    /// Reset scan state and return the new scan's id.
    pub fn start_scan(&mut self) -> u64 {
        self.scan_id += 1;
        self.is_loading = true;
        self.termination_status = None;
        self.groups.clear();
        self.all_processes.clear();
        self.expanded_group = None;
        self.group_measurements.clear();
        self.deep_settled = false;
        self.deep_scan_progress = None;
        self.scan_id
    }

    /// Apply per-process measurements in place. Membership does not change,
    /// so groups are not rebuilt; one-process groups pick up their value.
    pub fn apply_process_deep(&mut self, results: &[(i32, ProcessDeep)]) {
        let results: HashMap<i32, ProcessDeep> = results.iter().copied().collect();
        let update = |p: &mut ProcessMemory| {
            if let Some(deep) = results.get(&p.pid) {
                p.deep = *deep;
            }
        };
        self.all_processes.iter_mut().for_each(update);
        for g in &mut self.groups {
            g.processes.iter_mut().for_each(update);
        }
        if let Some(detail) = &mut self.current_detail
            && let Some(deep) = results.get(&detail.pid)
        {
            detail.deep = *deep;
        }
        self.resolve_group_deep();
        self.sort_groups();
    }

    pub fn apply_group_deep(&mut self, key: GroupKey, deep: GroupDeep) {
        self.group_measurements.insert(key, deep);
        self.resolve_group_deep();
        self.sort_groups();
    }

    pub fn finish_deep_scan(&mut self) {
        self.deep_settled = true;
        self.deep_scan_progress = None;
        self.resolve_group_deep();
        self.sort_groups();
    }

    /// Processes with a footprint value, and processes footprint could not read.
    pub fn deep_coverage(&self) -> (usize, usize) {
        let measured = self
            .all_processes
            .iter()
            .filter(|p| p.deep.memory().is_some())
            .count();
        let unavailable = self
            .all_processes
            .iter()
            .filter(|p| p.deep == ProcessDeep::Unavailable)
            .count();
        (measured, unavailable)
    }

    // ─── Health ─────────────────────────────────────────────────────────

    pub fn health_status(&self) -> (&'static str, ratatui::style::Color) {
        if let Some(mem) = &self.system_memory {
            let swap_pct = mem.swap_pct();
            let used_pct = mem.used_pct();
            if swap_pct > 80.0 || used_pct > 95.0 {
                return ("CRITICAL", ratatui::style::Color::Red);
            } else if swap_pct > 50.0 || used_pct > 85.0 {
                return ("WARNING", ratatui::style::Color::Yellow);
            } else {
                return ("OK", ratatui::style::Color::Green);
            }
        }
        ("UNKNOWN", ratatui::style::Color::Gray)
    }

    // ─── Actions ────────────────────────────────────────────────────────

    pub fn request_termination(&mut self) {
        self.termination_status = None;
        let Some((group_name, pid)) = self.selected_process() else {
            return;
        };
        let Some(pid) = pid else {
            if self.expanded_group.as_deref() != Some(group_name.as_str()) {
                self.toggle_expand();
            }
            self.selected_key = Some((group_name, None));
            return;
        };

        let target = self
            .groups
            .iter()
            .find(|group| group.name == group_name)
            .and_then(|group| group.processes.iter().find(|process| process.pid == pid));
        if let Some(process) = target
            && let Some(identity) = process.termination_identity
            && identity.pid() == pid
        {
            self.pending_termination = Some(TerminationTarget {
                name: process.name.clone(),
                identity,
            });
        } else {
            self.termination_status = Some(format!("Cannot verify PID {pid} for termination."));
        }
    }

    pub fn cancel_termination(&mut self) {
        self.pending_termination = None;
        self.termination_status = Some("Termination canceled.".into());
    }

    pub fn confirm_termination(&mut self, send: impl FnOnce(ProcessIdentity) -> io::Result<()>) {
        let Some(target) = self.pending_termination.take() else {
            return;
        };
        let pid = target.pid();
        self.termination_status = Some(match send(target.identity) {
            Ok(()) => format!("SIGKILL sent to PID {pid}."),
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => {
                format!("PID {pid} exited or changed identity.")
            }
            Err(error) => format!("SIGKILL to PID {pid} failed: {error}"),
        });
    }

    pub fn click_table(&mut self, row: u16, _col: u16) {
        let header_offset = self.table_area.y + 3;
        if row < header_offset {
            return;
        }
        // The table can be scrolled: a screen row shows item `offset + k`, not
        // item `k`. Screen row 0 under the header is item `offset`.
        let screen_idx = (row - header_offset) as usize;
        let visual_idx = screen_idx + self.group_state.offset();
        if visual_idx >= self.row_map.entries.len() {
            return;
        }
        self.group_state.select(Some(visual_idx));
        self.sync_from_visual(visual_idx);
    }
    /// While the detail popup is open, a left-click outside its area closes it.
    /// Clicks inside the popup are swallowed (it has no interactive widgets).
    /// Other mouse events are gated on `detail_view_open` by the caller.
    pub fn dismiss_popup_if_outside(&mut self, row: u16, col: u16) {
        let outside = self.popup_area.map_or(true, |r| {
            col < r.x || col >= r.x + r.width || row < r.y || row >= r.y + r.height
        });
        if outside {
            self.detail_view_open = false;
        }
    }

    // ─── Mouse clicks ───────────────────────────────────────────────────

    /// Handle one left-click at the given terminal position. The clicked row
    /// ALWAYS becomes the selected row — even on the second click of a
    /// double — so the toggle below acts on exactly the group under the
    /// cursor, never on a stale selection.
    pub fn click(&mut self, row: u16, col: u16, now: Instant) -> ClickAction {
        self.click_table(row, col);

        // The table is re-rendered between clicks, so any layout change
        // (expansion toggle, periodic re-sort) changes the row count. A
        // stored click from a different layout is stale: the same screen
        // position now shows a different row, and it must not read as double.
        let rows = self.row_map.entries.len();
        let is_double = self.last_click.is_some_and(|(r, c, t, rows_at_click)| {
            r == row
                && c == col
                && rows_at_click == rows
                && now.duration_since(t) < Duration::from_millis(DOUBLE_CLICK_MS)
        });

        let action = if is_double {
            match self.selected_process() {
                Some((_gi, Some(_pid))) => ClickAction::OpenDetail,
                Some((_gi, None)) => {
                    self.toggle_expand();
                    ClickAction::ToggleExpand
                }
                None => ClickAction::Select,
            }
        } else {
            ClickAction::Select
        };

        self.last_click = Some((row, col, now, rows));
        action
    }

    pub fn scroll_table(&mut self, up: bool) {
        if up {
            self.prev_group();
        } else {
            self.next_group();
        }
    }

    // ─── Paging ─────────────────────────────────────────────────────────

    /// Visible data rows: area height minus borders (2), header (1) and its
    /// bottom margin (1). Falls back to 1 before the first render.
    fn page_size(&self) -> usize {
        self.table_area.height.saturating_sub(5).max(1) as usize
    }

    pub fn page_up(&mut self) {
        let len = self.row_map.entries.len();
        if len == 0 {
            return;
        }
        let i = self
            .group_state
            .selected()
            .unwrap_or(0)
            .saturating_sub(self.page_size());
        self.group_state.select(Some(i));
        self.sync_from_visual(i);
    }

    pub fn page_down(&mut self) {
        let len = self.row_map.entries.len();
        if len == 0 {
            return;
        }
        let i = (self.group_state.selected().unwrap_or(0) + self.page_size()).min(len - 1);
        self.group_state.select(Some(i));
        self.sync_from_visual(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app_with_popup() -> App {
        let mut app = App::new();
        app.detail_view_open = true;
        // 10x10 popup with top-left at (col=5, row=5)
        app.popup_area = Some(Rect::new(5, 5, 10, 10));
        app
    }

    #[test]
    fn popup_click_outside_dismisses() {
        let mut app = app_with_popup();
        app.dismiss_popup_if_outside(0, 0); // top-left of screen — outside
        assert!(
            !app.detail_view_open,
            "outside click should close the popup"
        );
    }

    #[test]
    fn popup_click_inside_keeps_open() {
        let mut app = app_with_popup();
        app.dismiss_popup_if_outside(9, 9); // centre — inside
        assert!(
            app.detail_view_open,
            "inside click should keep the popup open"
        );
    }

    #[test]
    fn popup_dismiss_is_noop_when_closed() {
        let mut app = App::new();
        app.detail_view_open = false;
        app.dismiss_popup_if_outside(0, 0); // must not panic with popup_area == None
        assert!(!app.detail_view_open);
    }

    #[test]
    fn popup_boundary_is_half_open() {
        let mut app = app_with_popup();
        app.dismiss_popup_if_outside(5, 5); // top-left corner — inside
        assert!(app.detail_view_open, "corner (x,y) is inside");

        let mut app = app_with_popup();
        app.dismiss_popup_if_outside(5, 15); // col == x+width — outside
        assert!(!app.detail_view_open, "col == x+width is outside");
    }

    // ─── Sorting ────────────────────────────────────────────────────

    fn pm(pid: i32, name: &str, rss: u64, footprint: u64) -> ProcessMemory {
        let mut p = ProcessMemory::new(pid, name.to_string(), rss);
        p.deep = ProcessDeep::Measured(crate::footprint::Memory {
            footprint,
            compressed_or_swapped: footprint / 2,
        });
        p
    }

    #[test]
    fn children_follow_active_sort_with_pid_tiebreak() {
        let mut procs = vec![
            pm(1, "node", 100, 100),
            pm(3, "node", 50, 250),
            pm(2, "node", 50, 250), // footprint tie — pid tie-break
        ];
        App::sort_children(&mut procs, &SortColumn::Footprint, true);
        assert_eq!([procs[0].pid, procs[1].pid, procs[2].pid], [2, 3, 1]);
        // Ascending direction flips the key but keeps the pid tie-break ascending.
        App::sort_children(&mut procs, &SortColumn::Footprint, false);
        assert_eq!([procs[0].pid, procs[1].pid, procs[2].pid], [1, 2, 3]);
    }

    #[test]
    fn rows_without_a_value_sort_last_in_both_directions() {
        let mut unread = pm(4, "root-daemon", 900, 0);
        unread.deep = ProcessDeep::Unavailable;
        let mut pending = pm(5, "new", 800, 0);
        pending.deep = ProcessDeep::Pending;
        let mut procs = vec![unread, pm(1, "a", 1, 10), pending, pm(2, "b", 1, 0)];
        for desc in [true, false] {
            for col in [SortColumn::Footprint, SortColumn::CompressedOrSwapped] {
                App::sort_children(&mut procs, &col, desc);
                let pids: Vec<_> = procs.iter().map(|p| p.pid).collect();
                let measured = if desc { [1, 2] } else { [2, 1] };
                assert_eq!(
                    pids[..2],
                    measured,
                    "{col:?} desc={desc}: a real zero is a value"
                );
                assert_eq!(pids[2..], [4, 5], "{col:?} desc={desc}");
            }
        }
    }

    #[test]
    fn scan_results_update_groups_without_mixing_scans() {
        use crate::footprint::Memory;
        let mut app = App::new();
        app.group_mode = GroupMode::App;
        let scan = app.start_scan();
        let mut a = ProcessMemory::new(1, "Opera".into(), 100);
        a.deep = ProcessDeep::Pending;
        app.set_processes(vec![
            a,
            ProcessMemory::new(2, "Opera Helper".into(), 100),
            ProcessMemory::new(3, "Slack".into(), 10),
        ]);
        let m = |footprint| Memory {
            footprint,
            compressed_or_swapped: 1,
        };
        app.apply_process_deep(&[
            (1, ProcessDeep::Measured(m(40))),
            (2, ProcessDeep::Measured(m(40))),
            (3, ProcessDeep::Unavailable),
        ]);
        let opera = |app: &App| app.groups.iter().find(|g| g.name == "Opera").unwrap().deep;
        assert_eq!(
            opera(&app),
            GroupDeep::Pending,
            "member values are not added up"
        );
        assert_eq!(
            app.groups.iter().find(|g| g.name == "Slack").unwrap().deep,
            GroupDeep::Unavailable
        );

        app.apply_group_deep(vec![1, 2], GroupDeep::Measured(m(50)));
        assert_eq!(opera(&app), GroupDeep::Measured(m(50)));
        assert_eq!(app.groups[0].name, "Opera", "sorted by footprint");

        // Tab regroups from scanned data and keeps the measurement.
        app.cycle_group();
        app.cycle_group();
        assert_eq!(opera(&app), GroupDeep::Measured(m(50)));
        assert_eq!(app.deep_coverage(), (2, 1));

        let next = app.start_scan();
        assert!(next > scan);
        assert!(app.group_measurements.is_empty() && !app.deep_settled);
    }

    #[test]
    fn recalculate_respects_nondefault_sort() {
        // Amendment 1: a regroup under a nondefault sort must re-sort parents
        // too, not fall back to group_processes' internal TOTAL-desc order.
        let mut app = App::new();
        app.sort_column = SortColumn::Name;
        app.sort_desc = false;
        app.recalculate_from(&[pm(1, "bb", 100, 0), pm(2, "aa", 900, 0)]);
        assert_eq!(app.groups[0].name, "aa", "parents ordered by active key");
        assert_eq!(app.groups[0].processes[0].name, "aa");
    }

    // ─── Mouse + paging ─────────────────────────────────────────────

    fn app_with_rows(n: usize) -> App {
        let mut app = App::new();
        app.table_area = Rect::new(0, 6, 100, 24);
        app.row_map.entries = (0..n).map(|i| (format!("g{i}"), None)).collect();
        app
    }

    #[test]
    fn click_accounts_for_scroll_offset() {
        let mut app = app_with_rows(30);
        // Scrolled so item 7 is the first visible data row.
        *app.group_state.offset_mut() = 7;
        app.click_table(6 + 3, 10); // first data row on screen
        assert_eq!(
            app.selected_process(),
            Some(("g7".into(), None)),
            "click at first visible row selects the displayed item, not item 0"
        );
        app.click_table(6 + 3 + 2, 10);
        assert_eq!(app.selected_process(), Some(("g9".into(), None)));
    }

    #[test]
    fn click_ignores_header_and_past_end() {
        let mut app = app_with_rows(5);
        app.group_state.select(Some(2));
        app.click_table(6 + 2, 10); // header/margin rows
        assert_eq!(
            app.selected_process(),
            Some(("g2".into(), None)),
            "click above data rows is a no-op"
        );
        app.click_table(6 + 3 + 50, 10);
        assert_eq!(
            app.selected_process(),
            Some(("g2".into(), None)),
            "click past the list is a no-op"
        );
    }

    #[test]
    fn paging_moves_by_page_and_clamps() {
        let mut app = app_with_rows(30);
        app.group_state.select(Some(0));
        app.page_down();
        assert_eq!(
            app.selected_process(),
            Some(("g19".into(), None)),
            "page_size = 24-5 = 19"
        );
        app.page_down();
        assert_eq!(
            app.selected_process(),
            Some(("g29".into(), None)),
            "clamped to last row"
        );
        app.page_up();
        assert_eq!(app.selected_process(), Some(("g10".into(), None)));
        app.page_up();
        assert_eq!(
            app.selected_process(),
            Some(("g0".into(), None)),
            "clamped to first row"
        );
        app.page_up();
        assert_eq!(app.selected_process(), Some(("g0".into(), None)));
    }

    // ─── Double-click handling ──────────────────────────────────────

    fn t(ms: u64) -> Instant {
        Instant::now() - Duration::from_millis(10_000) + Duration::from_millis(ms)
    }

    #[test]
    fn double_click_expands_the_clicked_group_not_a_stale_selection() {
        // Regression: with group 0 expanded, double-clicking group 1's header
        // must expand group 1 — the old code skipped the selection update on
        // the second click and toggled the previous selection instead.
        let mut app = app_with_rows(3);
        app.expanded_group = Some("g0".into());
        let row1 = 6 + 3 + 1; // group 1's header row (group 0 header + 1 child)
        assert_eq!(app.click(row1, 10, t(0)), ClickAction::Select);
        assert_eq!(app.selected_process(), Some(("g1".into(), None)));
        assert_eq!(app.click(row1, 10, t(100)), ClickAction::ToggleExpand);
        assert_eq!(
            app.expanded_group.as_deref(),
            Some("g1"),
            "clicked group toggled"
        );
        assert_eq!(
            app.selected_process(),
            Some(("g1".into(), None)),
            "clicked row stays active"
        );
    }

    #[test]
    fn expansion_change_invalidates_double_click_tracking() {
        // Regression: after rows shift (expansion change + re-render), a fast
        // click at the same SCREEN position is a different row — it must not
        // toggle.
        let mut app = app_with_rows(5);
        app.expanded_group = Some("g0".into()); // rows below shift by group 0's children
        app.click(6 + 3 + 3, 10, t(0)); // select row 3 (group 3)
        assert_eq!(app.selected_process(), Some(("g3".into(), None)));
        // Group 0 collapses and the table re-renders: one row disappears.
        app.expanded_group = None;
        app.row_map.entries.remove(1);
        let action = app.click(6 + 3 + 3, 10, t(100));
        assert_eq!(
            action,
            ClickAction::Select,
            "shifted row must not read as double"
        );
        assert_eq!(app.expanded_group, None, "no accidental toggle");
    }

    #[test]
    fn double_click_on_child_row_requests_detail() {
        let mut app = app_with_rows(3);
        app.expanded_group = Some("g0".into());
        app.row_map.entries.insert(1, ("g0".into(), Some(0))); // child under group 0
        let child_row = 6 + 3 + 1;
        app.click(child_row, 10, t(0));
        assert_eq!(app.click(child_row, 10, t(100)), ClickAction::OpenDetail);
        assert_eq!(
            app.expanded_group.as_deref(),
            Some("g0"),
            "detail double-click must not collapse"
        );
    }

    #[test]
    fn rapid_third_click_does_not_oscillate() {
        let mut app = app_with_rows(3);
        let row0 = 6 + 3;
        app.click(row0, 10, t(0));
        assert_eq!(app.click(row0, 10, t(50)), ClickAction::ToggleExpand);
        // The re-render inserts group 0's child row (layout changed).
        app.row_map.entries.insert(1, ("g0".into(), Some(0)));
        // Third fast click is a plain select, not another toggle.
        assert_eq!(app.click(row0, 10, t(100)), ClickAction::Select);
        assert_eq!(app.expanded_group.as_deref(), Some("g0"));
    }

    #[test]
    fn selection_follows_group_after_reshuffle() {
        // The whole point of identity-based selection: groups re-sort on every
        // scan; after the row list is rebuilt, the highlight must stay on the
        // same GROUP, not the same physical row.
        let mut app = app_with_rows(3);
        app.selected_key = Some(("g2".into(), None));
        app.group_state.select(Some(2)); // g2's current physical row
        app.resync_selection();
        // Refresh re-sorts: g2 moves to the front.
        app.row_map.entries = vec!["g2".into(), "g0".into(), "g1".into()]
            .into_iter()
            .map(|n| (n, None))
            .collect();
        app.resync_selection();
        assert_eq!(
            app.group_state.selected(),
            Some(0),
            "highlight follows g2 to its new row"
        );
        assert_eq!(app.selected_process().map(|(n, _)| n), Some("g2".into()));
    }

    #[test]
    fn enter_toggles_clicked_group_identity_only() {
        // Regression for the reported bug: with "com" expanded, Enter/click on
        // "bb" must toggle bb and never touch com.
        let mut app = app_with_rows(3);
        app.expanded_group = Some("com".into());
        app.selected_key = Some(("bb".into(), None));
        app.group_state.select(Some(1)); // bb's header row
        app.row_map.entries = vec![
            ("com".into(), None),
            ("bb".into(), None),
            ("x".into(), None),
        ];
        app.toggle_expand();
        assert_eq!(app.expanded_group.as_deref(), Some("bb"));
        app.toggle_expand();
        assert_eq!(app.expanded_group, None);
    }
}
