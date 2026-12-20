//! The window's state and the one place it changes. Clicks, keys, drags, tests and an agent's
//! `--actions` JSON all become an [`Action`] and go through [`App::apply`], so whatever a person
//! can do, a script can do by name and check by name, without hunting for pixels.

use std::collections::HashSet;
use std::path::PathBuf;

use std::sync::mpsc::{Receiver, channel};

use rimstack_core::mods::demo;
use rimstack_core::mods::library::Library;
use rune::{TextEdit, Waker};
use rune_kit::shell::{DockDropTarget, DockEdge, DockLayout};
use serde::{Deserialize, Serialize};

use crate::game::Game;
use crate::language::tr;
use crate::layout::{self, Panel, Preset, Screen};
use crate::model::{Mods, Row, Side};
use crate::sorting;
use crate::{tr, tr_count, tr_n};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    /// Mods are named as they are shown; the first exact (case-blind) match wins.
    Select {
        name: String,
    },
    /// Selects several mods in one list: `only` these (the first leads), `add` them, `toggle`
    /// each (Ctrl+click), or the `range` of shown rows from the leading mod to the first named
    /// (Shift+click).
    SelectMods {
        mods: Vec<String>,
        #[serde(default)]
        how: crate::selection::How,
    },
    /// Selects every mod `side` shows (Ctrl+A).
    SelectAll {
        side: Side,
    },
    /// Back to the one leading mod (Escape).
    SelectClear,
    /// Adds every named inactive mod to the load order, as one undo step.
    ActivateMods {
        mods: Vec<String>,
    },
    /// Takes every named active mod out of the load order, as one undo step.
    DeactivateMods {
        mods: Vec<String>,
    },
    /// Puts the named mods side by side just before `before`, as one undo step (a dragged
    /// selection).
    MoveModsBefore {
        mods: Vec<String>,
        before: String,
    },
    /// Asks to move the named inactive local mods' folders to the Recycle Bin (Workshop mods,
    /// the game's own and active ones stay); without the question when the player turned it off.
    RecycleAsk {
        mods: Vec<String>,
    },
    /// Hides the mods asked about at once and moves their folders, one after another, off the
    /// window's thread. `dont_ask_again` turns the question off (Settings turns it back on).
    RecycleConfirm {
        #[serde(default)]
        dont_ask_again: bool,
    },
    RecycleCancel,
    /// Whether RimHub asks before `what` (a question with "Don't show this again").
    AskFirst {
        what: crate::prefs::Asked,
        on: bool,
    },
    Activate {
        name: String,
    },
    Deactivate {
        name: String,
    },
    Toggle {
        name: String,
    },
    /// Activates `name` alongside all its inactive installed requirements in topological order.
    ActivateWithRequirements {
        name: String,
    },
    /// Deactivates `name` and all active mods that depend on it as one undo step.
    DeactivateWithDependents {
        name: String,
    },
    /// Deactivates `name` even when active dependents remain (without removing them).
    DeactivateForce {
        name: String,
    },
    /// Activates every inactive installed requirement needed by currently active mods.
    ActivateAllNeeded,
    /// Puts `name` in the load order just before `before`.
    MoveBefore {
        name: String,
        before: String,
    },
    /// Puts `name` in the load order immediately after `after`.
    MoveAfter {
        name: String,
        after: String,
    },
    /// Auto-fixes inactive requirements and load-order rule violations for `name`.
    FixModIssues {
        name: String,
    },
    /// Copies `package_id` and switches to Downloads so a missing dependency can be fetched.
    FindDependency {
        package_id: String,
    },
    /// Steps selection to the next (`by > 0`) or previous (`by < 0`) related mod.
    SelectRelated {
        by: isize,
    },
    /// Dismisses the non-modal dependency action bar.
    DismissPrompt,
    /// Expands or collapses the "Required by" list beyond 6 rows.
    DepsDependentsToggle,
    Nudge {
        name: String,
        by: isize,
    },
    Filter {
        text: String,
    },
    /// Goes to the mod lists showing only what `text` filters to.
    ShowFiltered {
        text: String,
    },
    /// Looks through the mod folders again, without waiting to notice a change.
    ModsReread,
    /// Copies the newest save into RimHub's save backups, as Play does.
    SaveBackUp,
    Undo,
    Redo,
    Preset {
        preset: Preset,
    },
    /// A whole look: the preset's panels on the Mods tab and its matching options (screens as a
    /// rail or top tabs, row height, which columns show). The first run and Settings pick this.
    LayoutStyle {
        preset: Preset,
    },
    /// Apply the Simple or Advanced starting workspace.
    WorkspaceMode {
        simple: bool,
    },
    /// Shows a tab: Mods, Downloads or Lists, each with its own layout.
    Screen {
        screen: Screen,
    },
    ScreenBack,
    ListsSection {
        section: crate::lists::Section,
    },
    Open {
        panel: Panel,
    },
    Close {
        panel: Panel,
    },
    /// Docks `panel` against `target`'s edge (`Left`, `Right`, `Top`, `Bottom`, or `Center` to
    /// swap or replace), or against the whole window's edge without a target.
    Dock {
        panel: Panel,
        target: Option<Panel>,
        edge: DockEdge,
    },
    Maximize {
        panel: Panel,
    },
    Restore,
    SwipeSkip,
    SwipeAdd,
    SwipeRestart,
    /// Leafs through the pictures of the mod Mod Swipe offers.
    SwipePhoto {
        by: isize,
    },
    /// Shows the layout's editing chrome (grips, close and maximize, the closed panels, the
    /// presets). Nothing else changes; Done keeps what's arranged, Cancel puts it back.
    Customize,
    CustomizeDone,
    CustomizeCancel,
    /// Puts this workbench (every tab's layout, the navigation style and, if asked, the theme)
    /// on the clipboard as one `RIMHUB-SETUP-1:` code to share.
    SetupExport {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        include_theme: bool,
    },
    /// Applies a shared setup code (or a layout's JSON); `setup_undo` puts yours back.
    SetupImport {
        text: String,
        #[serde(default = "crate::setups::yes")]
        include_theme: bool,
    },
    SetupUndo,
    /// Starts RimWorld (refused, politely, for made-up mods). With something in the way (problems,
    /// a sort that would move mods, unsaved changes) it opens "Before you play" instead.
    Play,
    /// Launches RimWorld with the saved list, whatever is in the way.
    PlayForce,
    ResumeSave {
        file: String,
    },
    VersionsOptIn {
        on: bool,
    },
    VersionSnapshot {
        name: String,
    },
    VersionRestore {
        name: String,
        id: String,
    },
    VersionRestoreConfirm {
        name: String,
        id: String,
    },
    VersionRestoreCancel,
    VersionRestoreUndo {
        name: String,
        id: String,
    },
    VersionDelete {
        name: String,
        id: String,
    },
    /// Closes "Before you play".
    PlayClose,
    /// "Save and play": saves the load order, then starts RimWorld with it.
    PlaySave,
    /// "Sort first": applies the current load rules before play.
    PlaySort,
    /// "Show the problems": opens Issues on the first mod whose problems will cause errors.
    PlayProblems,
    /// Settings: whether Play starts the game's own program (`on`) or asks Steam to.
    LaunchDirectly {
        on: bool,
    },
    /// Settings: what Play gives the game when it starts it, as in Steam's launch options.
    LaunchArguments {
        text: String,
    },
    /// The game emptied its list of mods: use the list of the last launch from RimHub.
    GameResetUseLast,
    /// The game emptied its list of mods: use the file's.
    GameResetUseFile,
    /// Screens as tabs along the top or a rail down the left.
    StartupPage {
        page: Option<Screen>,
    },
    Navigation {
        nav: crate::prefs::Nav,
    },
    /// Whether Sort follows the hints in mods' patch files (RimStack's patch hints).
    PatchHints {
        on: bool,
    },
    /// How tall the mod lists' rows are.
    ModRows {
        density: crate::prefs::ModRows,
    },
    ModColumn {
        column: crate::prefs::ModColumn,
        on: bool,
    },
    /// Shows the load order by a column, without changing it: `""` for the load order itself, or
    /// `load`, `name`, `author`, `version`, `package`, `updated`, `downloaded`, `activated` or
    /// `size`, with ` down` for the other way.
    ActiveOrder {
        by: String,
    },
    /// Sizes a column of the load order, in points; `null` gives it its usual width back.
    ModColumnWidth {
        column: crate::prefs::ModColumn,
        width: Option<u16>,
    },
    /// Every column back to its usual width and place.
    ModColumnsReset,
    /// Where Workshop pages open: the Steam client, or the browser.
    WorkshopDestination {
        steam: bool,
    },
    /// What the right-hand inspector shows: the selected mod, or every issue in the load order.
    /// A sort on show takes it over until it's kept or cancelled.
    Inspect {
        view: crate::workbench::Inspector,
    },
    /// The Details view's tab: `about`, `order` or `files`.
    DetailsTab {
        tab: crate::workbench::DetailsTab,
    },
    /// Selects the next (`by` 1) or previous (`by` -1) mod with an error in the load order, or
    /// with an advisory when there are no errors.
    IssueStep {
        by: isize,
    },
    /// Hides the "doesn't list RimWorld 1.x" advisories for the current game version, or shows
    /// them again.
    IgnoreAdvisories {
        on: bool,
    },
    IssuesAdvisoriesToggle,
    /// Collapses or opens every category heading of one list.
    CollapseAll {
        side: Side,
        collapsed: bool,
    },
    /// Goes to the mod the selected error group's stack trace points at.
    LogsShowInMods,
    /// Copies the selected error group's first line and stack trace.
    LogsCopyTrace,
    /// Writes the load order to `ModsConfig.xml`, keeping a backup beside it.
    Save,
    /// Puts the load order back as it was last saved.
    Revert,
    UseOutsideOrder,
    KeepMyOrder,
    /// Sorts the active order as one undo step using the rules currently available.
    Sort,
    /// Shows every proposed move with its reason.
    SortPreview,
    /// Keeps the sort on show (one step for undo).
    SortApply,
    SortCancel,
    /// Keeps the load order as a list named `name` (replacing RimHub's list of that name).
    ListSnapshot,
    ListSave {
        name: String,
    },
    /// Puts a list in the editor as one undo step; nothing reaches the game until Save.
    ListLoad {
        name: String,
    },
    /// Puts the load order kept before a save, sort, list or hunt back in the editor (one undo
    /// step); nothing reaches the game until Save. `id` is its id in `--describe`'s history.
    EarlierRestore {
        id: u64,
    },
    /// Takes back a change in the journal ("What RimHub changed"), through the writer that made
    /// it; refused when what it changed is no longer as it left it.
    HistoryTakeBack {
        id: u64,
    },
    ListDelete {
        name: String,
    },
    /// The hub: marks one news item read or unread; `id` is its id in `--describe`'s hub.
    HubRead {
        id: String,
        read: bool,
    },
    /// The hub: marks every item the filters show read (not the ones they hide).
    HubReadAll,
    /// The hub: whose news to show: `"active"` (the load order), `"installed"`, or
    /// `{"mod": {"name": "Example Tools"}}`.
    HubWorkshop {
        visible: bool,
        first: bool,
    },
    HubScope {
        scope: crate::hub::view::Scope,
    },
    /// The hub: shows only these kinds of item (`steam`, `commit`, `release`, `about`,
    /// `rim_world`, `you`); an empty list shows all.
    HubSources {
        only: Vec<crate::hub::Source>,
    },
    /// The hub: shows only what's unread.
    HubUnreadOnly {
        on: bool,
    },
    /// The hub: how far back to look: `"last_launch"`, `"all"` or `{"days": 7}`.
    HubSince {
        since: crate::hub::view::Since,
    },
    /// The hub: shows a row in full (opening it marks it read) or folds it again.
    HubMore {
        id: String,
        open: bool,
    },
    /// The hub: opens the item's page in the browser and marks it read.
    HubOpen {
        id: String,
    },
    /// The hub: hides (or shows again) a mod's news and leaves it out of the unread count.
    HubMute {
        name: String,
        muted: bool,
    },
    /// The hub: shows or folds the list of muted mods, where each can be unmuted.
    HubMutedList {
        open: bool,
    },
    /// The hub: opens or closes the Sources popover (Git releases, Workshop links, RimWorld news).
    HubSourcesMenu {
        open: bool,
    },
    /// The hub, stacked on a narrow window: shows the Workshop suggestions instead of the feed
    /// (`false` shows the feed again).
    HubSuggestions {
        open: bool,
    },
    /// The hub: clears the kept items, not what's read or muted.
    HubForget,
    /// Turns on asking GitHub, GitLab and Codeberg for the releases of Git mods (off until then).
    HubGitReleases {
        on: bool,
    },
    /// Also asks about Workshop mods whose About page links to a Git repository (off until then).
    HubGitReleasesWorkshop {
        on: bool,
    },
    /// The hub: copies a news item's title and note.
    HubCopy {
        id: String,
    },
    /// Turns on asking Steam for RimWorld's own announcements, at most once a day (off until then).
    HubNews {
        on: bool,
    },
    /// Checks the Hub's scope, or one installed mod by name.
    HubRefresh {
        #[serde(default)]
        name: Option<String>,
    },
    /// Updates the installed mod described by a pending news item.
    HubUpdate {
        id: String,
    },
    /// Settings: shows a section (and clears the search).
    SettingsPage {
        page: crate::settings_screen::Page,
    },
    /// Settings: "Find a setting", over every section; `""` shows the section again.
    SettingsFind {
        text: String,
    },
    /// Settings: everything on a section that differs from its default goes back.
    SettingsReset {
        page: crate::settings_screen::Page,
    },
    /// Settings: Play guesses again how to start the game.
    LaunchWayReset,
    /// What mods not listing the installed game do: `warn`, `this_version` or `never`.
    VersionWarnings {
        mode: crate::prefs::VersionMode,
    },
    /// The high-contrast theme, or the theme used before it.
    HighContrast {
        on: bool,
    },
    /// Opens or closes the list of installed fonts.
    FontPicker {
        open: bool,
    },
    /// The family the window is written in; `null` for RimHub's own.
    FontSet {
        family: Option<String>,
    },
    /// A list the filter matches nothing in: all its mods faded, or none.
    FilteredOut {
        dimmed: bool,
    },
    /// How many copies of the game's logs RimHub keeps (0, 5, 10, 25 or 50).
    LogsKept {
        count: usize,
    },
    /// Opens RimHub's data folder, settings folder or theme.json.
    SettingsFolderOpen {
        place: crate::settings_screen::Place,
    },
    /// Steam checks RimWorld's files against its own copy.
    GameVerify,
    /// Asks before moving the mods' settings out of the game's Config folder.
    ModSettingsAsideAsk,
    /// Moves every `Mod_*.xml` to a folder of RimHub's (History moves them back); refused while
    /// the game runs.
    ModSettingsAside,
    ModSettingsAsideCancel,
    /// Puts the list from before RimHub or RimStack first saved in the editor, unsaved.
    OriginalListUse,
    /// Which releases RimHub's own update check looks for.
    UpdateChannel {
        beta: bool,
    },
    /// Hours between RimHub's own update checks: 1, 6, 24 or 168.
    UpdateEvery {
        hours: u32,
    },
    ListRename {
        name: String,
        to: String,
    },
    /// A list (or, without a name, the load order) as text RimStack and RimSort read.
    ListExport {
        #[serde(default)]
        name: Option<String>,
    },
    /// Adds the named mods to the end of the list `name` (those it has already stay put).
    ListAdd {
        name: String,
        mods: Vec<String>,
    },
    /// Keeps the package IDs found in pasted text as a list.
    ListImport {
        name: String,
        text: String,
    },
    /// Reads a load order file (ModsConfig.xml, RimSort's list, `.rml`, a save, RimStack JSON or
    /// text) into a list named after the file, off the window's thread.
    ListOpenFile {
        path: String,
    },
    /// Writes the current load order as `ModsConfig.xml` to `path`, off the window's thread.
    /// Headless/agent runs refuse to replace an existing file unless `overwrite` is set.
    ListSaveFile {
        path: String,
        #[serde(default)]
        overwrite: bool,
    },
    /// Adds the mods of the list `name` that aren't active to the end of the load order, keeping
    /// the mods already there in place, as one undo step.
    ListAddToOrder {
        name: String,
    },
    /// Queues the mods a list add is waiting on from Downloads; they join the load order once
    /// installed.
    ListQueueMissing,
    /// Dismisses the offer to queue a list add's missing mods.
    ListPendingDismiss,
    /// Makes the load order the game alone, or the game and its expansions.
    ListNew {
        expansions: bool,
    },
    /// Says a Rentry.co page is public and waits for Publish.
    RentryAsk,
    RentryCancel,
    RentryPublish,
    /// Copies the published page's link, or the code that edits it.
    RentryCopy {
        #[serde(default)]
        code: bool,
    },
    RentryDismiss,
    /// Compares the list `name` with the list `with`, or with the load order without one: what's
    /// only in each, in both, and loads in another place.
    ListCompare {
        name: String,
        #[serde(default)]
        with: Option<String>,
    },
    ListCompareClose,
    /// Every mod in each section of the comparison, or the first few.
    ListCompareShowAll {
        on: bool,
    },
    /// Marks the inactive mods the list `name` has (filter word `in:list:<name>`), to build a
    /// load order again from it; `None` marks nothing.
    ListReference {
        #[serde(default)]
        name: Option<String>,
    },
    /// Orders the Inactive list: `""` by category under headings, `group`, or `name`, `author`,
    /// `version`, `package`, `updated`, `downloaded` or `size`, with ` down` for the other way.
    /// Kept in the settings.
    InactiveOrder {
        by: String,
    },
    /// Marks every installed mod as seen, so none is "New" until more are installed (Play does
    /// this when the game starts).
    NewSeen,
    /// Takes one term (a pill: `is:new`, `author:ann`) out of the Mods filter, leaving the rest.
    FilterRemove {
        word: String,
    },
    /// The Inactive panel's New tab: `on` shows only the new mods (`is:new`), off shows all.
    NewShow {
        on: bool,
    },
    /// Activates every new inactive mod, each where its rules put it, as one undo step.
    NewActivate,
    /// Opens the command palette, with `query` typed in.
    PaletteOpen {
        #[serde(default)]
        query: Option<String>,
    },
    PaletteClose,
    /// Runs the palette's entry `at` (the first when not given) among those `query` finds.
    PaletteRun {
        query: String,
        #[serde(default)]
        at: Option<usize>,
    },
    /// Opens the mod's folder in the system's file manager (a window only; headless runs queue it).
    OpenFolder {
        name: String,
    },
    /// Opens the mod's Steam Workshop page in the browser (a window only, as `OpenFolder`).
    OpenWorkshop {
        name: String,
    },
    CopyToLocal {
        name: String,
    },
    CopyToLocalConfirm {
        name: String,
    },
    CopyToLocalCancel,
    /// Reads pasted Workshop links or ids, collections and Git links, and says what each is.
    DownloadsPaste {
        text: String,
    },
    /// Queues a Workshop subscription through the Steam client.
    DownloadsSubscribe {
        id: String,
    },
    /// Queues what a mod needs and doesn't have.
    AddRequirements {
        name: String,
    },
    /// Queues the replacement suggested for a mod.
    ReplacementAdd {
        name: String,
    },
    ReplacementShow {
        name: String,
    },
    SteamCmdAsk,
    SteamCmdCancel,
    SteamCmdInstall,
    /// Opens Valve's page on SteamCMD.
    SteamCmdHelp,
    /// Queues what the paste understood as new, and starts (or resumes) the queue.
    DownloadsStart,
    /// Queues a failed or cancelled download again, by its queue id.
    DownloadsRetry {
        id: u32,
    },
    /// Stops a queued or running download; removes a finished one from the list.
    DownloadsCancel {
        id: u32,
    },
    DownloadsClearFinished,
    /// Shows one part of the Downloads screen.
    DownloadsSection {
        section: crate::downloads::Section,
    },
    ChangedOpen,
    ChangedFilter {
        only: crate::mod_updates::Only,
    },
    ChangedPage {
        page: usize,
    },
    ChangedShow {
        uid: u32,
    },
    ChangedOpenNotes {
        uid: u32,
    },
    ChangedFetchNotes,
    /// Asks Steam and Git now whether installed mods have updates (Workshop mods, SteamCMD
    /// copies, Git checkouts in the Mods folder, watched Workshop items).
    ModUpdatesCheck,
    /// Opens the Updates section of Downloads.
    ModUpdatesOpen,
    /// Checks for mod updates by themselves, every `mod_check_minutes`, or only when asked.
    ModUpdatesAuto {
        on: bool,
    },
    /// Minutes between two checks by themselves: 1, 5, 10, 15, 30 or 60.
    ModUpdatesEvery {
        minutes: u64,
    },
    /// Updates one mod the check found behind, through the Downloads queue: pulls a checkout,
    /// downloads a SteamCMD copy again, asks Steam to download its own, or downloads a watched
    /// item. Named by `#uid`, name or package ID, or a watched item's Workshop id.
    ModUpdate {
        name: String,
    },
    /// Queues every installed mod's waiting update.
    ModUpdateAll,
    /// Queues the waiting updates of one list on the Updates screen: Steam's, SteamCMD's or
    /// Git's. Nothing is updated until this or `mod_update` is asked.
    ModUpdateGroup {
        group: crate::mod_updates::remote::Group,
    },
    /// Downloads again, with SteamCMD, the copies whose version isn't known, so their updates
    /// are found from then on.
    ModUpdatesTrack,
    /// Opens or folds a part of the Updates screen: `steam-inactive`, `steamcmd-inactive` or
    /// `git`.
    ModUpdatesFold {
        section: String,
    },
    /// Starts Steam (`steam://open/main`), which the updates it was asked for wait on.
    ModUpdatesStartSteam,
    /// Shows a mod from the Updates screen in the load order and selects it.
    ModUpdatesShow {
        name: String,
    },
    /// Picks the language RimHub is shown in, by tag: `en`, `de`, `es`, `fr`, `it`, `pl`,
    /// `pt`, `ru` or `ko`.
    LanguageSet {
        locale: String,
    },
    /// Picks a theme by key: `rimhub-dark`, `rimhub-light`, `midnight`, `oled`, `daylight`,
    /// `contrast`, or `own` (the player's `theme.json`).
    ThemeSet {
        theme: crate::theme::ThemeName,
    },
    /// Text size, 1 as designed.
    TextSize {
        scale: f32,
    },
    /// The whole interface's size, as a browser's zoom.
    UiScale {
        scale: f32,
    },
    ReduceMotion {
        on: bool,
    },
    /// The sidebar folded to icons, or showing its labels.
    SidebarCompact {
        on: bool,
    },
    /// Opens Settings beside the dock (a locked layout too: it's not a rearrangement).
    SettingsOpen,
    SettingsClose,
    /// Reads a log into the Logs panel: the file at `path`, or without one the newest log the
    /// installed game wrote.
    LogsOpen {
        #[serde(default)]
        path: Option<String>,
    },
    /// A made-up log of about `lines` lines whose errors point at the mods shown.
    LogsGenerate {
        lines: usize,
    },
    /// Shows only the log's lines holding `text` (case-blind); empty shows them all.
    LogsFilter {
        text: String,
    },
    LogsPage {
        page: crate::logs::Page,
    },
    LogsHistory,
    LogsPin {
        on: bool,
    },
    LogsSource,
    /// Selects an error group without disturbing the raw search.
    LogsSelectGroup {
        at: usize,
    },
    /// Selects a line of the log by its number (1-based) and jumps to it.
    LogsSelectLine {
        line: usize,
        #[serde(default)]
        #[serde(skip_serializing_if = "crate::logs::LineSelection::is_only")]
        how: crate::logs::LineSelection,
    },
    /// Selects the visible range between two log line numbers (1-based).
    LogsSelectRange {
        from: usize,
        to: usize,
    },
    /// Keeps only the focused line selected.
    LogsClearSelection,
    /// Copies all selected log lines in log order.
    LogsCopySelection,
    /// What the Logs panel's left side lists: `errors` (the error groups) or `mods` (the errors
    /// counted by the mod they point at).
    LogsView {
        view: crate::logs::View,
    },
    /// Lists only the error groups that point at the mod `name` (as the log's Mods view names
    /// it); without a name, the ones that point at no mod.
    LogsOnlyMod {
        #[serde(default)]
        name: Option<String>,
    },
    /// Lists every error group again.
    LogsEveryMod,
    /// Shows a launch's log from the launches column: `"last"` (the newest the game wrote),
    /// `"previous"` (the one before), or `{"recorded": n}` (a launch RimHub recorded, 0 the
    /// newest; its kept log, or what was recorded of it when none was kept).
    LogsPick {
        log: crate::launches::Pick,
    },
    /// Whether the selected problem's stack trace wraps its long lines.
    LogsWrapTrace {
        on: bool,
    },
    /// Whether long lines in the log wrap.
    LogsWrapLines {
        on: bool,
    },
    /// Narrows the error groups to those whose first line or mods hold `text`.
    LogsFilterErrors {
        text: String,
    },
    /// Opens out (or folds) the errors like group `at`, which differ only in their last word.
    LogsToggleRun {
        at: usize,
    },
    /// Highlights the `at`th mod of the Mods view, without narrowing to it.
    LogsSelectMod {
        at: usize,
    },
    /// Whether the since-the-last-clean-launch card lists the mods.
    LogsSinceList {
        on: bool,
    },
    /// Folds the Errors list to its header in a narrow window, or opens it again, so the reader
    /// has the page.
    LogsListFold {
        on: bool,
    },
    /// Makes a recorded launch's load order (without `launch`, the last clean one's) the list
    /// on the Mods screen. Nothing is written until Save.
    LogsUseList {
        #[serde(default)]
        launch: Option<usize>,
    },
    /// Reads the log shown again.
    LogsReread,
    /// Opens the log's file with the system's program for it.
    LogsOpenFile,
    /// Copies the log's path.
    LogsCopyPath,
    /// Copies line `line` (1-based), or the selected one.
    LogsCopyLine {
        #[serde(default)]
        line: Option<usize>,
    },
    /// Opens the menu of line `line` (1-based), or of the selected one.
    LogsLineMenu {
        #[serde(default)]
        line: Option<usize>,
    },
    /// Goes to a mod an error points at, on the Mods screen.
    LogsGoToMod {
        name: String,
    },
    /// Shows the first run's steps (at `step`, 0-based, when given): what was found, community
    /// data, sorting, appearance, Start.
    FirstRunShow {
        #[serde(default)]
        step: Option<usize>,
    },
    /// Shows step `step` (0-based) of the first run.
    FirstRunStep {
        step: usize,
    },
    /// Uses `path` as one of the game's folders (`game`, `workshop` or `config`) and looks for the
    /// game again; without a path, goes back to the folder found.
    FirstRunFolder {
        folder: crate::first_run::Folder,
        #[serde(default)]
        path: Option<String>,
    },
    /// Ends the first run for good: the game it found is read in, and the community data fetched
    /// when it's wanted.
    FirstRunStart,
    /// Starts the intro tour at its first step (Settings, Ctrl+K "Take the tour").
    TourStart,
    /// Shows step `to` (0-based) of the tour.
    TourStep {
        to: usize,
    },
    /// Leaves the tour; it isn't shown by itself again.
    TourSkip,
    /// Ends the tour after its last step.
    TourDone,
    /// Starts a mod hunt: about half of the load order's suspects are switched off (in RimHub's
    /// list only; Save writes it), to find the mod that breaks the game by halves.
    HuntStart,
    /// Answers the round on show: `works` true when the game no longer breaks.
    HuntAnswer {
        works: bool,
    },
    /// Ends the hunt and puts the load order back as it began.
    HuntCancel,
    /// Ends a hunt that found its mod: the load order it began with, less that mod.
    HuntDropFound,
    /// Opens the folder the newest save was copied to when the hunt began (a window only;
    /// headless runs queue it).
    HuntOpenBackups,
    /// Reads the installed game's saves again (made-up mods get made-up saves).
    SavesRead,
    /// Opens the newest recorded picture of a save's whole map in the system's viewer.
    SavesOpenMap {
        name: String,
    },
    SavesGallery {
        open: bool,
        #[serde(default)]
        colony: Option<String>,
        #[serde(default)]
        frame: Option<usize>,
    },
    /// Selects a save by its file name or shown name.
    SavesSelect {
        name: String,
    },
    /// Shows only the saves whose name holds `text` (case-blind); empty shows them all.
    SavesFilter {
        text: String,
    },
    /// Shows one RimSaves folder's saves; empty shows every folder.
    SavesFolder {
        folder: String,
    },
    /// Lists every missing and added mod of the selected save, not just the first few.
    SavesShowAll {
        on: bool,
    },
    /// Shows every colony on the Saves screen again, instead of the one open.
    SavesOverview,
    /// Puts a save's mods (the selected save's without a name) in the load order as one undo
    /// step; the game gets it only on Save.
    SavesUseList {
        #[serde(default)]
        name: Option<String>,
    },
    /// Keeps a save's mods (the selected save's without `save`) as a list named `name`.
    SavesKeepList {
        name: String,
        #[serde(default)]
        save: Option<String>,
    },
    /// Opens the game's saves folder (a window only; headless runs queue it).
    SavesOpenFolder,
    /// Opens the folder holding the earlier versions UI Rethemed - Saves kept when a save was
    /// saved over (a window only; headless runs queue it).
    SavesOpenVersions {
        name: String,
    },
    /// Reads the saves for the Stats screen again (unchanged saves come from the cache) and
    /// shows it.
    StatsRead,
    /// Stops a running read after the save it is on; what was read is kept.
    StatsStop,
    /// Selects a world on the Stats screen, by its colony's name or its key.
    StatsSelect {
        world: String,
    },
    /// Leaves a world out of Stats (all its saves), or counts it again.
    StatsExcludeWorld {
        world: String,
        excluded: bool,
    },
    /// Leaves one save out of Stats (by file name), or counts it again.
    StatsExcludeSave {
        file: String,
        excluded: bool,
    },
    /// Shows the worlds and saves left out of Stats too.
    StatsShowExcluded {
        show: bool,
    },
    /// Lists every save of the selected world, not the newest few and the earliest.
    StatsShowAllSaves {
        show: bool,
    },
    /// Lists every most-used and unused mod, not the first few.
    StatsAllMods {
        all: bool,
    },
    /// Shows a mod Stats lists in the Mods screen's lists.
    StatsShowMod {
        name: String,
    },
    /// Lists the game's mod settings files again and shows the Mod settings panel (made-up mods
    /// get made-up files).
    ModSettingsScan,
    /// Which files the Mod settings panel lists.
    ModSettingsFilter {
        show: crate::mod_settings::Filter,
    },
    /// Selects the mod a settings file belongs to and shows the file on the Details view's
    /// Settings tab.
    ModSettingsShow {
        file: String,
    },
    /// Opens the game's `Config` folder (a window only; headless runs queue it).
    ModSettingsOpenFolder,
    /// Puts a settings file's path on the clipboard.
    ModSettingsCopyPath {
        file: String,
    },
    /// Asks before setting aside a settings file whose mod isn't installed.
    ModSettingsSetAsideAsk {
        file: String,
    },
    /// Moves that file out of `Config` (a copy is kept; History puts it back); refused while the
    /// game runs.
    ModSettingsSetAside {
        file: String,
    },
    /// Types into the Mod settings screen's search box.
    ModSettingsSearch {
        text: String,
    },
    /// Opens a settings file in the Mod settings screen's editor.
    ModSettingsOpen {
        file: String,
    },
    /// Sets one setting of a file (an unsaved change); `path` is from the editor's rows. Only a
    /// mod that's on can be changed, and not while the game runs.
    ModSettingsEdit {
        file: String,
        path: String,
        value: String,
    },
    /// Sets one setting of the file on show to the default its mod's DLL gives (an unsaved
    /// change, like any edit).
    ModSettingsResetField {
        path: String,
    },
    /// Adds an item to a list setting of the file on show (a copy of its last one, to edit; an
    /// unsaved change). `path` is the list's.
    ModSettingsAddItem {
        path: String,
    },
    /// Removes one item of a list setting (an unsaved change; a list keeps at least one).
    /// `path` is the item's, like `.../tags/li[2]`.
    ModSettingsRemoveItem {
        path: String,
    },
    /// Lists only the settings that differ from their defaults, or all of them.
    ModSettingsOnlyChanged {
        on: bool,
    },
    /// Starts typing into one number or text setting.
    ModSettingsField {
        file: String,
        path: String,
    },
    /// Shows the file's XML instead of its settings, or back.
    ModSettingsRawToggle,
    /// Throws away the unsaved changes.
    ModSettingsDiscard,
    /// Writes the unsaved changes through the backed-up, journalled write path.
    ModSettingsSave,
    /// Reads Progress Renderer's state again and shows the Timelapse screen.
    TimelapseScan,
    /// Queues Progress Renderer and Harmony, which it needs, as Steam subscriptions.
    TimelapseGet,
    /// Picks a capture preset for the setup (nothing is written until `TimelapseApply`).
    TimelapsePreset {
        preset: crate::timelapse::setup::Preset,
    },
    /// Sets one field of the setup: `interval` (hours), `time_of_day`, `format`, `quality`,
    /// `height`, `smooth`. The preset becomes Custom.
    TimelapseField {
        key: String,
        value: String,
    },
    /// Chooses the folder new pictures go to. The folder they went to before stays scanned.
    TimelapseFramesFolder {
        path: String,
    },
    /// Opens the folder new pictures go to in the file browser, making RimHub's own one first.
    TimelapseOpenFramesFolder,
    /// Writes the setup into Progress Renderer's settings file: backed up, in History, refused
    /// while the game runs.
    TimelapseApply,
    /// Uses the pictures of a run the player reloaded away from too, or leaves them out.
    TimelapseKeepReloaded {
        on: bool,
    },
    /// Looks in the `manually/` folders (pictures taken by hotkey) too, or leaves them out.
    TimelapseIncludeManual {
        on: bool,
    },
    /// Starts a project over a colony's whole run (by id, seed, name or "seed/tile") and opens it.
    TimelapseNew {
        colony: String,
    },
    /// Opens a project (by id or name) in the editor.
    TimelapseOpen {
        project: String,
    },
    /// Leaves the editor for the projects; the last edits are saved first.
    TimelapseClose,
    /// Starts, saves, or cancels a project title draft in the editor.
    TimelapseRenameStart,
    TimelapseRenameSave,
    TimelapseRenameCancel,
    /// `rename` (with `name`), `duplicate`, `delete` (the pictures stay) or `restore` the
    /// project deleted last.
    TimelapseProject {
        op: String,
        #[serde(default)]
        project: String,
        #[serde(default)]
        name: Option<String>,
    },
    /// Applies a render preset (Share, Quick look, Best quality, Small GIF) to the open project.
    TimelapseRenderPreset {
        preset: crate::timelapse::project::RenderPreset,
    },
    /// Edits the open project: the range (`from`, `to`, `whole_run`), the speed (`nth`,
    /// `per_year`, `max_frames`, `fps`, `hold`), the picture (`size`, `fit`, `format`, `zoom`,
    /// `pan`) and the overlays (`date`, `date_form`, `date_corner`, `hour`, `name`, `name_text`,
    /// `name_corner`, `style`, `text_size`, `year_pop`). The preset becomes Custom when a
    /// render setting changes.
    TimelapseEdit {
        #[serde(flatten)]
        edit: crate::timelapse::editor::Edit,
    },
    /// Leaves one picture (by file name) out of the video, or puts it back.
    TimelapseLeaveOut {
        frame: String,
        out: bool,
    },
    /// Moves the playhead to picture `frame` of the video.
    TimelapseSeek {
        frame: usize,
    },
    /// Moves the playhead by `by` pictures, and pauses.
    TimelapseStep {
        by: i32,
    },
    /// Picks a picture (by file name) in the filmstrip; the playhead goes to it.
    TimelapseFocus {
        file: String,
    },
    /// Plays the preview, or pauses it.
    TimelapsePlay {
        on: bool,
    },
    /// Plays the preview over and over, or once.
    TimelapseLoop {
        on: bool,
    },
    /// Shrinks the project's pictures for the preview again.
    TimelapsePrepare,
    /// Stops shrinking pictures.
    TimelapsePrepareCancel,
    /// Looks for FFmpeg again: RimHub's copy, the chosen path, then the PATH.
    TimelapseFfmpegFind,
    /// Points RimHub at an FFmpeg program by its full path (`None` forgets the choice).
    TimelapseFfmpegPath {
        path: Option<String>,
    },
    /// Downloads RimHub's own copy of FFmpeg (Windows): checked against a pinned checksum.
    TimelapseFfmpegGet,
    /// Stops that download.
    TimelapseFfmpegCancel,
    /// Deletes RimHub's own copy of FFmpeg, and nothing else.
    TimelapseFfmpegRemove,
    /// Chooses the one folder videos are written to (`None`: RimHub's own `timelapse/videos`).
    TimelapseOut {
        path: Option<String>,
    },
    /// Makes the video of the open project (its format, speed, size and overlays), off the
    /// window's thread.
    TimelapseExport,
    /// Stops the video being made; nothing is kept.
    TimelapseExportCancel,
    /// Opens the video last made.
    TimelapseMadeOpen,
    /// Shows the folder of the video last made.
    TimelapseMadeShow,
    /// Opens the export dialog for a modpack (`.rhml`) of the load order: its list, where each
    /// mod comes from, and the settings files of the mods that are on.
    ModpackExportAsk,
    ModpackDraftEdit {
        field: String,
        value: String,
    },
    ModpackDraftSave,
    ModpackDraftOpen {
        name: String,
    },
    ModpackDraftRefresh,

    ProfileCapture {
        name: String,
    },
    ProfileStore,
    ProfileReview {
        name: String,
    },
    /// Ticks or clears one settings file in the export dialog.
    ModpackExportToggle {
        file: String,
    },
    /// Ticks or clears one mod of the load order in the export dialog (by shown name, package
    /// ID or `#uid`). Clearing it also clears its settings files.
    ModpackExportMod {
        name: String,
    },
    /// Ticks all the mods of the load order in the export dialog, or clears them all.
    ModpackExportMods {
        all: bool,
    },
    ModpackExportCancel,
    /// Makes the modpack at `path` (`.rhml` is added if missing), off the window's thread.
    ModpackExportTo {
        path: String,
    },
    /// Reads and checks the modpack at `path`, off the window's thread, then shows the preview.
    ModpackImportFrom {
        path: String,
    },
    /// Ticks or clears one settings file in the import preview.
    ModpackImportToggle {
        file: String,
    },
    /// Ticks or clears a missing mod in the import preview.
    ModpackMissingToggle {
        index: usize,
    },
    /// Queues the checked missing mods in Downloads.
    ModpackGetMissing,
    /// Copies the usable links for missing mods from the import preview.
    ModpackCopyLinks,
    ModpackImportCancel,
    /// Adds the pack's list to Lists and writes the ticked settings files as one journal entry
    /// (refused while the game runs).
    ModpackImportConfirm,
    /// Opens the folder RimHub copies saves into.
    SavesOpenBackups,
    /// Types into Find in files' box and checks the pattern; Return (or `find_start`) searches.
    FindQuery {
        text: String,
    },
    /// Searches the text of mods' files for `text` (or what's in the box), off the window's
    /// thread, results streaming in.
    FindStart {
        #[serde(default)]
        text: Option<String>,
    },
    /// Stops the search running; what it found stays.
    FindCancel,
    /// Which mods' files to read: `active`, `inactive`, `installed`, `selected`, `local`,
    /// `workshop`, or `settings` (the game's mod settings files).
    FindWhere {
        place: crate::find::Place,
    },
    /// Turns a search option on or off (flips it without `on`): `case`, `word`, `regex`, or a
    /// folder left out: `languages`, `source`, `textures`, `git`.
    FindSwitch {
        switch: crate::find::Switch,
        #[serde(default)]
        on: Option<bool>,
    },
    /// The file types read: `xml, cs`, or `.` for every text file.
    FindTypes {
        text: String,
    },
    /// Searches the text in the loaded file preview.
    FindPreviewQuery {
        text: String,
    },
    /// Shows only the results whose line, file or mod holds `text`.
    FindFilter {
        text: String,
    },
    /// Shows only one mod's results, by its shown name; without one, every mod's.
    FindPick {
        #[serde(default)]
        name: Option<String>,
    },
    /// Selects a result row (0-based, as shown) and previews its file.
    FindSelect {
        row: usize,
    },
    /// Selects the next (`by` 1) or previous (-1) match row.
    FindStep {
        by: isize,
    },
    /// Folds or unfolds a mod's or a file's heading row.
    FindFold {
        row: usize,
    },
    /// Opens the selected match's file with the system (a window only; headless runs queue it).
    FindOpenResult,
    FindOpenFolder,
    /// Goes to the selected match's mod on the Mods screen.
    FindShowInMods,
    FindCopyLine,
    FindCopyPath,
    /// Goes to the previous or next matching line of the preview, round the ends.
    FindPreviewStep {
        by: isize,
    },
    FindPreviewWrap {
        on: bool,
    },
    /// Runs a recent search again (0 = the newest), with the options it had.
    FindRecent {
        at: usize,
    },
    /// Shows every mod with matches on the Mods screen: its filter becomes `in:search`.
    FindShowMods,
    /// On a narrow window: shows the scope (where to look, file types, folders left out) instead
    /// of the results, or back.
    FindSide {
        on: bool,
    },
    UpdateAuto {
        on: bool,
    },
    UpdateCheck,
    UpdateInstall,
    UpdateDismiss,
    /// Downloads the community databases that are on (RimSort's rules, the works-on list for
    /// this game version). The only fetch RimHub makes besides the updater's, and only when asked.
    CommunityFetch,
    /// Switches a community database on or off: `rules` (Sort follows them) or `works_on` (mods
    /// it names get no version advisory).
    DatabaseToggle {
        database: crate::community::Database,
        on: bool,
    },
    /// Turns "Ask after games" on or off: after a game started from RimHub ends, a banner asks
    /// whether you can say if its mods worked. Off until you turn it on.
    ReportsAsk {
        on: bool,
    },
    /// Says yes to the banner: the finished game becomes the one to answer questions about.
    SurveyOpen,
    /// Opens the survey for the game RimHub started that is still running, with "Ask after
    /// games" on. Leaves the after-game banner as it is; answers given now are kept for it.
    SurveyNow,
    /// Closes the banner without answering; `never` also turns asking off.
    SurveyDismiss {
        #[serde(default)]
        never: bool,
    },
    /// Closes the open survey without sending anything.
    SurveyCancel,
    /// Shows the privacy note, with a button that turns "Ask after games" on.
    ReportsNote,
    /// Sets the reports server's address (empty clears it: nothing is sent).
    ReportsUrl {
        url: String,
    },
    /// Builds the report for the open survey and shows exactly what would be sent.
    SurveyPreview,
    /// Leaves the review and goes back to the questions.
    SurveyBack,
    /// Sends what the review showed (or keeps it to send next time when the server can't be
    /// reached). Only after `survey_preview` for this very draft.
    SurveySend,
    /// Makes a new install ID. With `delete_first`, asks the server to delete the answers sent
    /// with the old one first, and keeps the old ID if it can't.
    ReportsForgetInstall {
        #[serde(default)]
        delete_first: bool,
    },
    /// The anonymous install hash reports carry; `copy` also puts it on the clipboard.
    ReportsInstallHash {
        #[serde(default)]
        copy: bool,
    },
    /// Sets one mod's answer in the open survey: `worked`, `didnt` or `unknown` (the default).
    SurveyAnswer {
        #[serde(rename = "mod")]
        target: String,
        answer: crate::session::Answer,
    },
    /// Lists every mod of the survey's game, not just the first 15.
    SurveyShowAll,
    /// Searches the survey's mods by name or package ID; empty clears it.
    SurveySearch {
        text: String,
    },
    /// Opens the answers page at any time, without a game having run.
    AnswersOpen,
    /// Opens or closes the send queue under the top bar's indicator: answers not sent yet and
    /// this run's sends.
    AnswersQueue {
        open: bool,
    },
    /// Clears the sent and refused sends from the send queue; ones still waiting stay.
    AnswersQueueClear,
    /// Marks one or more mods worked or didn't work for the current RimWorld version, or
    /// (`unknown`) removes a local mark. Kept locally until reviewed and sent.
    ModAnswer {
        mods: Vec<String>,
        answer: crate::session::Answer,
    },
    /// Searches the active mods on the answers page; empty clears it.
    AnswersSearch {
        text: String,
    },
    /// Which mods the answers page lists: `to_answer`, `answered` or `all`.
    AnswersFilter {
        show: crate::answers::Filter,
    },
    /// The answers page's order: `load_order`, `name` or `my_answer`.
    AnswersSort {
        by: crate::answers::Sort,
    },
    /// A rule of your own: `first` loads before `then`. Outranks the community's and the mods'.
    UserRuleAdd {
        first: String,
        then: String,
    },
    UserRuleRemove {
        first: String,
        then: String,
    },
    /// Waits for a click on the mod the selected one should load `after` or `before`; without
    /// `how`, stops waiting.
    UserRulePick {
        #[serde(default)]
        how: Option<crate::yours::Pick>,
    },
    /// Your note on a mod: `text` (empty removes it) and, when given, its tags (`raids, late`).
    /// Kept by package ID, so every copy of the mod shares it.
    NoteSet {
        name: String,
        text: String,
        #[serde(default)]
        tags: Option<String>,
    },
    /// Selects the mod and opens its note for writing in Details.
    NoteEdit {
        name: String,
    },
    /// Closes the note being written, leaving the note as it was.
    NoteCancel,
    ModColour {
        name: String,
        colour: Option<String>,
    },
    ModGroupAsk {
        mods: Vec<String>,
    },
    ModGroup {
        mods: Vec<String>,
        tag: String,
    },
    ModGroupCancel,
    /// Restores the version and problem warnings hidden for a mod.
    WarnAgain {
        name: String,
    },
    /// Sets a texture inside a mod aside: `file` (a .png, as a path inside the mod) is renamed
    /// with `.rimstack-hidden` added, its .dds with it, so the game skips it. Recorded, so it can
    /// be put back exactly.
    HideFile {
        name: String,
        file: String,
    },
    /// Puts a set-aside texture back under its own name.
    UnhideFile {
        name: String,
        file: String,
    },
    /// Puts back every texture set aside in the mod.
    UnhideAll {
        name: String,
    },
    /// Makes this copy of a mod installed more than once the one in the load order (in the other
    /// copy's place), as one undo step; the game gets it on Save.
    CopyUse {
        name: String,
    },
    CopyRemoveAsk {
        name: String,
    },
    CopyRemoveConfirm,
    CopyRemoveCancel,
    /// Unsubscribes from Steam Workshop mods, named as shown, by package ID or `#uid`: the
    /// Workshop ones among them, after the confirmation (unless the player said not to ask).
    /// They leave both lists at once (the active ones as one undo step) and Downloads queues
    /// the unsubscription; the others are left out with a sentence each.
    Unsubscribe {
        mods: Vec<String>,
    },
    /// What the confirmation's Unsubscribe runs.
    UnsubscribeConfirm,
    UnsubscribeCancel,
    /// Ticks or clears the open confirmation's "Don't show this again".
    ConfirmDontAsk {
        on: bool,
    },
    /// Answers the open confirmation.
    ConfirmYes,
    ConfirmNo,
    /// Whether `what` asks before it acts (Settings' "Ask before …"): `unsubscribe`.
    AskBefore {
        what: String,
        on: bool,
    },
    /// Puts `name` right after the mods your rules say it loads after, which it's above now:
    /// the one-mod fix for a broken rule of yours (Sort fixes them all).
    UserRuleFix {
        name: String,
    },
    /// Adds RimSort's own rules (`<data>/RimSort/dbs/userRules.json`) to yours, as RimStack does.
    UserRulesImport,
    /// Adds RimSort's tags for the instance in use to the notes' tags, keeping the tags you set.
    /// RimSort's files are only read.
    #[serde(rename = "rimsort_tags_import")]
    RimSortTagsImport,
    /// Takes back the last RimSort tags import this run: removes the tags it added.
    #[serde(rename = "rimsort_tags_undo")]
    RimSortTagsUndo,
    /// Opens the Workshop page of the mod suggested to replace `name`.
    ReplacementOpen {
        name: String,
    },
    /// Stops suggesting a replacement for `name`; without `name`, suggests every ignored one
    /// again.
    ReplacementIgnore {
        #[serde(default)]
        name: Option<String>,
    },
    /// Types into the Workshop browser's box; Return (or `workshop_search`) searches.
    WorkshopBookmark,
    WorkshopRecall {
        at: usize,
    },
    WorkshopForget {
        at: usize,
    },
    WorkshopQuery {
        text: String,
    },
    /// Searches the Workshop for `text` (or what's in the box): words, `w:<id>`, `t:<tag>`,
    /// `d:<expansion app id>`, `m:<id>` (mods needing it), `a:<author>`, or a pasted link.
    WorkshopSearch {
        #[serde(default)]
        text: Option<String>,
    },
    /// Sorts the results by an id from `workshop.sorts`, such as `popular-all` or `recent`.
    WorkshopSort {
        sort: String,
    },
    /// Ticks a type or game version tag (`Mod`, `1.6`): `include` shows only those, otherwise
    /// hides them. Ticked again, clears it.
    WorkshopTag {
        tag: String,
        include: bool,
    },
    /// The same for a required expansion, by its Steam app id.
    WorkshopDlc {
        app: String,
        include: bool,
    },
    /// Clears one filter by its chip id (`tag:1.6`, `dlc:1826140`, `owned`, `incompatible`), or
    /// every filter without one.
    WorkshopClear {
        #[serde(default)]
        chip: Option<String>,
    },
    /// Sets a Workshop switch, or flips it without `on`.
    WorkshopSwitch {
        switch: crate::workshop::Switch,
        #[serde(default)]
        on: Option<bool>,
    },
    /// The next page of results.
    WorkshopMore,
    /// Expands or collapses the opened Workshop item's description.
    WorkshopDescription {
        #[serde(default)]
        expanded: Option<bool>,
    },
    /// Opens an item's details by its Workshop id; without one, closes them.
    WorkshopSelect {
        #[serde(default)]
        id: Option<String>,
    },
    /// Shows what an item requires, what needs it, its author's other items, or a collection's.
    WorkshopRelated {
        which: crate::workshop::Related,
        #[serde(default)]
        id: Option<String>,
    },
    /// Back from a related list to the search's results.
    WorkshopBack,
    /// Queues an item (the opened one without `id`) on Downloads, with what it requires that
    /// isn't installed when `with_requirements`.
    WorkshopAdd {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        with_requirements: bool,
    },
    /// Keeps an opened Workshop collection as a list named after it: installed mods by package
    /// ID, the rest by Workshop ID (`steam:<id>`) until installed.
    WorkshopSaveList {
        #[serde(default)]
        id: Option<String>,
    },
    /// Watches an item for updates, or stops (RimStack's `watchedMods`): the item opened when
    /// `id` is left out. Updates are checked while the window is open.
    WorkshopWatch {
        #[serde(default)]
        id: Option<String>,
    },
    /// Opens an item's Workshop page, or its change notes (a window only).
    WorkshopOpenPage {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        change_notes: bool,
    },
    /// Narrow windows: shows the filters in place of the results, or hides them.
    WorkshopFilters {
        open: bool,
    },
    /// Downloads the Workshop database (RimSort's) that searching without a key uses.
    WorkshopDatabaseDownload,
    /// Checks a Steam Web API key with Steam and keeps it in the system's credential store
    /// (the key box's without `key`). Never printed.
    WorkshopKeyKeep {
        #[serde(default)]
        key: Option<crate::workshop::Secret>,
    },
    WorkshopKeyForget,
    /// Counts every mod's textures again and finds the textures two active mods both ship,
    /// off the window's thread.
    TexturesRead,
    /// Opens texture conflicts filtered to the named mod.
    ModTextureConflicts {
        name: String,
    },
    /// Stops the textures job running; what it already did stays done.
    TexturesStop,
    /// Which part of the Textures screen shows: `conflicts`, `replaces` or `dds`.
    TexturesPart {
        part: crate::textures::Part,
    },
    /// Shows only the conflicting textures, and pairs of mods, whose name holds `text`.
    TexturesFilter {
        text: String,
    },
    /// Picks the pair of mods `first` and `then` (either order) that share textures.
    TexturesPair {
        first: String,
        then: String,
    },
    /// Picks one of the pair's textures by its name (`things/item/steel`) or file name.
    TexturesSelect {
        texture: String,
    },
    /// Picks a replacement on Replaces the game's by its texture name and, optionally, its mod.
    TexturesReplacePick {
        texture: String,
        #[serde(default)]
        name: Option<String>,
    },
    /// Folds or unfolds a folder in a mod's replaced textures.
    TexturesReplaceFold {
        name: String,
        folder: String,
    },
    /// Shows faint textures at full strength on Replaces the game's; their files aren't changed.
    TexturesBoost {
        on: bool,
    },
    /// The next (`by` 1) or previous (-1) conflicting texture, into the next pair at the end.
    TexturesStep {
        by: isize,
    },
    /// Shows the texture `side_by_side`, as a `wipe`, or as its `difference`.
    TexturesLook {
        look: crate::textures::Look,
    },
    /// Moves the slider's divider `at` a fraction of the way across, 0 to 1.
    TexturesSplit {
        at: f32,
    },
    /// Zooms the comparison to `scale` (1 to 8), keeping the spot `around` ([x, y] fractions
    /// of the frame; the middle when left out) in place.
    TexturesZoom {
        scale: f32,
        #[serde(default)]
        around: Option<[f32; 2]>,
    },
    /// Moves the image by fractions of the visible frame.
    TexturesPan {
        x: f32,
        y: f32,
    },
    /// Back to the whole picture with the divider in the middle.
    TexturesResetView,
    /// Uses the texture picked (every texture of the pair with `all`) from the `earlier` mod,
    /// setting the later one's file aside, or from the `later` one, putting it back.
    TexturesKeep {
        from: crate::textures::Keep,
        #[serde(default)]
        all: bool,
    },
    /// Lists every mod with textures on the DDS side, not only the active ones.
    TexturesAllMods {
        on: bool,
    },
    /// Picks a mod on the DDS side; without a name, none.
    TexturesPick {
        #[serde(default)]
        name: Option<String>,
    },
    /// Up to 1.6: writes a DDS beside each PNG without one in `name` (every mod waiting without).
    TexturesConvert {
        #[serde(default)]
        name: Option<String>,
    },
    /// Up to 1.6: converts again where the PNG changed after its DDS was made.
    TexturesRebuild,
    /// Deletes the DDS files RimHub or RimStack made in one mod, if unchanged since.
    TexturesRemove {
        name: String,
    },
    /// Leaves a mod out of "convert remaining" (or puts it back in).
    TexturesSkip {
        name: String,
        on: bool,
    },
    /// Reads every DDS file's header and lists those the game refuses or that hide a packed
    /// texture.
    TexturesAudit,
    /// From 1.7: lists the Workshop mods' DDS files that show the same picture as their PNG.
    TexturesFindSpare,
    /// Closes the list a check or a search for spare files opened.
    TexturesCloseFound,
    /// Folds or unfolds one mod of that list.
    TexturesFold {
        group: usize,
    },
    /// Asks before something that changes many files: `remove_all`, `set_aside`, `delete_spare`.
    TexturesAsk {
        ask: crate::textures::Ask,
    },
    /// Does what was asked.
    TexturesConfirm,
    /// Leaves what was asked undone.
    TexturesCancelAsk,
    /// Opens the picture viewer on picture `index` (from 0): the Workshop browser's opened item
    /// (`workshop`), or an installed mod's (`mod`: the selected one, or `name`).
    GalleryOpen {
        source: crate::gallery::Source,
        #[serde(default)]
        index: usize,
        #[serde(default)]
        name: Option<String>,
    },
    /// The next picture (`by` 1) or the one before (-1), round the end.
    GalleryStep {
        by: i32,
    },
    /// Picture `index` (from 0); one that failed to load is tried again.
    GalleryGo {
        index: usize,
    },
    /// Adds an installed Workshop mod's Workshop pictures, asked of Steam now.
    GalleryWorkshop,
    GalleryClose,
    /// Opens the mod menu of a mod (the Menu key, Shift+F10): its entries act on every chosen mod
    /// when the mod is one of several chosen.
    ModMenu {
        name: String,
    },
    /// Opens the menu of the tag heading over the first mod `name` of its run in `side`'s list.
    TagMenu {
        side: Side,
        name: String,
    },
    /// Folds (or opens) the tag heading over `name` in `side`'s list: its mods hide or show.
    TagFold {
        side: Side,
        name: String,
    },
    /// Takes the tag of the heading over `name` off every mod in `side`'s list that's in the same
    /// category under it (their notes keep their other tags).
    TagTakeOff {
        side: Side,
        name: String,
    },
    /// Follows a link in a description or a note: a Workshop item that's installed is shown in
    /// the lists, anything else (web or Steam links only) opens in the browser or Steam.
    OpenLink {
        url: String,
    },
    /// Opens the page the mod's author gave (a web link only).
    ModOpenPage {
        name: String,
    },
    /// Opens the mod's Workshop page in the Steam client (`steam`) or the browser.
    ModWorkshopPage {
        name: String,
        steam: bool,
    },
    /// Puts the mod's name, package ID or Workshop link on the clipboard.
    ModCopy {
        name: String,
        what: crate::mod_menu::Copied,
    },
    /// Opens a Git checkout's repository page (its `origin`, read off the window's thread).
    ModGitPage {
        name: String,
    },
    /// Queues a fast-forward pull of a Git checkout in the game's Mods folder, through Downloads.
    ModGitUpdate {
        name: String,
    },
    /// Takes `tag` off the named mods' notes (a mod without it is left as it was).
    ModUntag {
        mods: Vec<String>,
        tag: String,
    },
    /// Sets aside (`on`) or brings back the game version warning of each named mod; the rest of
    /// the mod's warnings are left alone.
    ModVersionIgnore {
        mods: Vec<String>,
        on: bool,
    },
    /// Reads the named Workshop mod's change notes from its Workshop page, off the window's
    /// thread (Details' "Latest changes" card).
    LatestFetch {
        name: String,
    },
    /// Opens or closes the category choices under Details' "Filed under".
    DetailsFiling {
        open: bool,
    },
    /// Selects the mods `side` shows that aren't selected, and drops those that are (Ctrl+I).
    SelectInvert {
        side: Side,
    },
    /// Shows or closes the Keyboard page (F1, `?`).
    ShortcutsOpen,
    ShortcutsClose,
    NoticesOpen,
    NoticesClose,
    NoticesClear,
    /// Opens RimHub's issues page in the browser; nothing is sent by itself.
    ReportProblem,
    /// Shows the log of the game's last start.
    LastStartOpen,
    /// Moves a column of the load order (Ctrl+Left, Ctrl+Right on its heading) `by` places.
    ModColumnMove {
        column: crate::prefs::ModColumn,
        by: i32,
    },
    /// Runs the Actions an assistant proposal lists, as one undo step; refused if the load order
    /// moved since the proposal was made. Nothing reaches the game until Save.
    AssistantApprove {
        id: u64,
    },
    /// Approves a patch proposal and writes the patch without turning RimHub Patches on.
    AssistantApproveOnly {
        id: u64,
    },
    /// Drops a proposal; nothing changes.
    AssistantDismiss {
        id: u64,
    },
    /// Shows what a proposal is about on the Mods screen.
    AssistantView {
        id: u64,
    },
    /// Chooses how the assistant answers (OpenRouter, Ollama, LM Studio or a server of your own).
    AssistantUse {
        backend: crate::assistant::openai::Backend,
    },
    /// Back to the setup cards.
    AssistantSwitch,
    /// Allows (or stops) sending questions to a backend. Nothing is sent before it is allowed.
    AssistantConsent {
        backend: crate::assistant::openai::Backend,
        allow: bool,
    },
    /// The address of a server of your own.
    AssistantUrl {
        url: String,
    },
    AssistantModel {
        id: String,
    },
    /// Keeps the chosen backend's key in the system's credential store. The key never shows in
    /// `--describe`, the journal or a log.
    AssistantSetKey {
        key: crate::assistant::openai::Secret,
    },
    AssistantForgetKey,
    /// Asks the assistant. Needs the backend allowed, a key where one is used, and a model.
    AssistantAsk {
        text: String,
    },
    /// Stops the answer being written.
    AssistantStop,
    /// Clears the chat.
    AssistantNew,
    AssistantRemove {
        index: usize,
    },
    AssistantDetach {
        index: usize,
    },
    AssistantHistory {
        index: Option<usize>,
    },
    AssistantForgetHistory,
    AssistantLaunch,

    /// Shows, or puts away, what the next question would send, redacted.
    AssistantPreview {
        show: bool,
    },
    AssistantRetry,
    /// Model steps one question may take, 4 to 20.
    AssistantSteps {
        steps: usize,
    },
    /// Opens the assistant with a mod or a log error group attached to your next question.
    AssistantAskAbout {
        about: crate::assistant::chat::About,
        name: String,
    },
    /// Passive error review: off, once after each game session, or during play. Anything but off
    /// sends redacted log errors to the backend, so it needs that backend allowed first.
    AssistantReviewMode {
        mode: crate::assistant::chat::review::Mode,
    },
    /// Reviews the log's new errors now, whatever the mode.
    AssistantReviewNow,
    /// Automatic reviews allowed a day, 1 to 20.
    AssistantReviewsPerDay {
        count: u32,
    },
    /// Opens or minimises the floating assistant chat (the bubble's window).
    AssistantFloat {
        open: bool,
    },
    /// The floating chat's size, kept for next time.
    AssistantFloatSize {
        width: f32,
        height: f32,
    },
    /// Moves the round assistant button to a corner of the window.
    AssistantBubbleCorner {
        corner: crate::assistant::chat::Corner,
    },
    /// Shows or hides the round assistant button at the window's corner.
    AssistantBubble {
        show: bool,
    },
}

pub struct App {
    pub mods: Mods,
    /// The mod Details, the dependency lens and the arrows follow: the leading one selected.
    pub selected: Option<u32>,
    /// Every mod selected with `selected`, in one list, when there are several (see
    /// `crate::selection`); a selection without `selected` in it counts as just `selected`.
    pub selection: Vec<u32>,
    pub filter: TextEdit,
    /// The Mods filter's terms (`is:new`, `author:ann`), shown as pills beside the box; the box
    /// holds only the plain text after them (`crate::filter::split`).
    pub filter_pills: Vec<String>,
    /// The layout of the tab showing; the other tabs' wait in `stashed`.
    pub layout: DockLayout<Panel>,
    pub screen: Screen,
    pub screen_history: Vec<Screen>,
    pub stashed: std::collections::BTreeMap<Screen, DockLayout<Panel>>,
    /// Where the layout is kept; `None` keeps it for this run only (headless runs, `--fresh`).
    pub layout_path: Option<PathBuf>,
    pub skipped: HashSet<u32>,
    /// The last thing that happened, said in the status bar.
    pub notice: String,
    pub source: rimstack_core::base::sentence::Sentence,
    /// While the layout is being customized: the layout as it was, for Cancel to put back.
    pub customizing: Option<crate::workbench::CustomizeStart>,
    /// The setup an import replaced, for `SetupUndo`.
    pub setup_before: Option<crate::setups::Before>,
    /// The inspector's view and the Details view's tab.
    pub inspector: crate::workbench::Inspector,
    pub details_tab: crate::workbench::DetailsTab,
    pub advisories_expanded: bool,
    /// The open dropdown menu, by key (view state, like the palette's text).
    pub menu: Option<&'static str>,
    pub row_popup: Option<rune::PopupMenuRequest>,
    /// Menus asked for by key or action, the Keyboard page, repository pages being read.
    pub mod_menu: crate::mod_menu::State,
    pub shell: crate::shell::State,
    pub swipe: crate::swipe::State,
    pub rentry: crate::rentry::State,
    pub steamcmd: crate::steamcmd::State,
    pub versions: crate::versions::State,
    pub local_copy: Option<crate::local_copy::Pending>,
    /// Text waiting for the window to put on the clipboard.
    pub clipboard: Option<String>,
    /// The installed game; `None` for made-up mods, which can't be saved.
    pub game: Option<Game>,
    pub live: crate::live::Live,
    /// Games started from RimHub, and the question asked when one ends.
    pub sessions: crate::session::Sessions,
    /// Reports: the install key, the outbox and the way they are sent.
    pub reports: crate::reports::Reports,
    /// The answers page's search and the "Show answered" switch.
    pub answers: crate::answers::Answers,
    /// A sort on show, waiting to be kept or dropped.
    pub sort: Option<sorting::Preview>,
    pub(crate) sort_files: sorting::FileRules,
    sort_checked: Option<(u64, u64)>,
    pub startup: Option<crate::agent::Startup>,
    /// Wakes the window when a save finishes; `None` headless, where saves run in place.
    pub waker: Option<Waker>,
    /// Theme, text size and the rest of Settings.
    pub settings: crate::prefs::Settings,
    saving: Option<Receiver<Result<SavedOrder, String>>>,
    pub lists: crate::lists::Lists,
    /// Earlier load orders and the journal of what RimHub changed.
    pub history: crate::history::History,
    /// What changed in the mods: the news feed and what's been read.
    pub hub: crate::hub::Hub,
    pub palette: crate::palette::State,
    /// Previews decoded at the size shown, bounded by count and bytes.
    pub images: crate::images::Images,
    /// Folders and pages to open, handed to the system by the window and never by a headless run.
    pub opening: Vec<crate::info::Opening>,
    /// The paste box and the download queue.
    pub downloads: crate::downloads::Downloads,
    pub mod_updates: crate::mod_updates::Updates,
    /// The Logs panel: a log read and grouped off the window's thread.
    pub logs: crate::logs::Logs,
    /// The first run's steps while they show, in place of the whole window.
    pub first_run: Option<crate::first_run::FirstRun>,
    /// The intro tour's step and where its anchors were drawn.
    pub tour: crate::tour::Tour,
    /// The run was asked for the installed game (a release window, `--installed`), found or not:
    /// the setup then looks on the disk rather than making folders up.
    pub wants_game: bool,
    /// The Saves screen: the game's saves read off the window's thread, compared with the list.
    pub saves: crate::saves::Saves,
    /// The Stats screen: playtime and colony facts from the saves, grouped into worlds.
    pub stats: crate::stats::Stats,
    /// The assistant's proposals, waiting for the player to approve or dismiss them.
    pub assistant: crate::assistant::State,
    /// The assistant's conversation: backend, consent, key, transcript.
    pub chat: crate::assistant::chat::Chat,
    /// The game's mod settings files, listed and read off the window's thread; never written.
    pub mod_settings: crate::mod_settings::ModSettings,
    /// The Timelapse screen: Progress Renderer, its setup, and the frames it made.
    pub timelapse: crate::timelapse::Timelapse,
    /// `.rhml` modpacks: the export and import dialogs.
    pub modpack: crate::modpack::flow::Modpack,
    /// Find in files: a search of mods' files off the window's thread, and its results.
    pub find: crate::find::Find,
    /// The Textures screen: conflicts between mods and DDS files, read off the window's thread.
    pub textures: crate::textures::Textures,
    pub updates: crate::update_actions::Updates,
    deps_cache: std::cell::RefCell<crate::deps::DepCache>,
    /// Mod folders' published Workshop ids, read on first use.
    pub(crate) published_ids:
        std::cell::RefCell<std::collections::HashMap<PathBuf, Option<String>>>,
    pub dep_prompt: Option<crate::deps::DepPrompt>,
    pub deps_dependents_expanded: bool,
    pub demo_deps: bool,
    /// A mod hunt under way.
    pub hunt: Option<crate::hunt::Hunt>,
    /// Where a hunt is kept between runs, and the newest save copied before one.
    pub hunt_keeper: crate::hunt::Keeper,
    /// The community's rules and works-on list, fetched when asked.
    pub community: crate::community::CommunityData,
    /// Your own load rules.
    pub yours: crate::yours::Yours,
    /// Your notes on mods.
    pub notes: crate::notes::Notes,
    /// Importing RimSort's tags into those notes.
    pub rimsort_tags: crate::rimsort_tags::State,
    /// What Details read off the selected mod's files.
    pub facts: crate::facts::Facts,
    /// The load order's columns: what was measured for them.
    pub columns: crate::columns::Columns,
    /// Why the installed mods could not be read, when they could not (the made-up ones show).
    pub unread: Option<String>,
    /// Textures set aside inside mods.
    pub hidden: crate::hidden::SetAside,
    /// Mods installed more than once, worked out when the mods change.
    pub copies: crate::copies::Copies,
    pub copy_removal: crate::copy_removal::Removal,
    /// A confirmation over the window, waiting for the player's answer.
    pub confirm: Option<crate::confirm::Ask>,
    /// The Workshop mods the unsubscribe confirmation asks about.
    pub unsubscribe: crate::unsubscribe::Unsubscribe,
    /// The Workshop browser: searches, the opened item, the database and the key's state.
    pub workshop: crate::workshop::Workshop,
    /// The picture viewer, over the window while it's open.
    pub gallery: crate::gallery::Gallery,
    /// The Inactive list's "New" mods and the record they're worked out from.
    pub inactive: crate::inactive::Inactive,
    /// The list Inactive marks as a reference, and the lists being compared.
    pub reference: crate::reference::Reference,
    /// "Before you play" and the launch settings' box.
    pub play: crate::before_play::State,
    /// The Settings screen's section, search, font list and troubleshooting.
    pub options: crate::settings_screen::State,
}

/// The journal, knowing each writer's take-back: a writer that notes its changes registers here.
fn journal_writers() -> crate::history::History {
    let mut history = crate::history::History::default();
    history.register(crate::lists::ORDER, crate::lists::take_back_order);
    history.register(crate::textures::JOURNAL, crate::textures::take_back);
    history.register(
        crate::settings_screen::JOURNAL,
        crate::settings_screen::take_back,
    );
    history.register(
        crate::mod_updates::applied::JOURNAL,
        crate::mod_updates::applied::take_back,
    );
    history.register(
        crate::timelapse::export::JOURNAL,
        crate::timelapse::export::take_back,
    );
    history.register(
        crate::assistant::patch::JOURNAL,
        crate::assistant::patch::take_back,
    );
    history.register(
        crate::mod_settings::write::JOURNAL,
        crate::mod_settings::write::take_back,
    );
    history
}

struct SavedOrder {
    ids: Vec<String>,
    /// The load order the save replaced, kept as an earlier one once it's written.
    before: Vec<String>,
    uids: Vec<u32>,
    at: std::time::Instant,
}

impl App {
    pub fn demo() -> App {
        // One set of distinct mods, every 19th in the load order, so no name is on both sides.
        let (mut active, mut inactive) = (Vec::new(), Vec::new());
        let mut made_up = demo::generate(2300);
        crate::inactive::made_up_facts(&mut made_up);
        for (i, m) in made_up.into_iter().enumerate() {
            if i % 19 == 0 {
                active.push(m)
            } else {
                inactive.push(m)
            }
        }
        let mut app = App::with(
            Mods::new(active, inactive),
            rimstack_core::base::sentence::Sentence::named(
                "2,300 made-up mods (--installed reads yours)",
            ),
        );
        app.demo_deps = true;
        crate::notes::made_up(&mut app);
        crate::hidden::made_up(&mut app);
        crate::inactive::made_up(&mut app);
        // Made-up RimSort rules to import, read from no file.
        app.yours.rimsort = Some(crate::yours::RimSortRules::MadeUp(
            crate::yours::made_up_rimsort(&app.mods),
        ));
        // Made-up RimSort tags to import, for the first-run and Settings scenes.
        app.rimsort_tags.source = Some(crate::rimsort_tags::made_up(&app.mods));
        app
    }

    pub fn with(mods: Mods, source: impl Into<rimstack_core::base::sentence::Sentence>) -> App {
        let selected = mods.list(Side::Active).first().copied();
        let community = crate::community::CommunityData::made_up(&mods);
        App {
            community,
            yours: Default::default(),
            hunt_keeper: Default::default(),
            notes: Default::default(),
            rimsort_tags: Default::default(),
            facts: Default::default(),
            columns: Default::default(),
            unread: None,
            hidden: Default::default(),
            copies: Default::default(),
            copy_removal: Default::default(),
            confirm: None,
            unsubscribe: Default::default(),
            workshop: Default::default(),
            gallery: Default::default(),
            inactive: Default::default(),
            reference: Default::default(),
            play: Default::default(),
            options: Default::default(),
            mods,
            selected,
            selection: Vec::new(),
            filter: TextEdit::new(""),
            filter_pills: Vec::new(),
            layout: Preset::Workbench.layout(),
            screen: Screen::Mods,
            screen_history: Vec::new(),
            stashed: Default::default(),
            layout_path: None,
            skipped: HashSet::new(),
            notice: String::new(),
            source: source.into(),
            customizing: None,
            setup_before: None,
            inspector: Default::default(),
            details_tab: Default::default(),
            advisories_expanded: true,
            menu: None,
            row_popup: None,
            mod_menu: Default::default(),
            shell: Default::default(),
            swipe: Default::default(),
            rentry: Default::default(),
            steamcmd: Default::default(),
            versions: Default::default(),
            local_copy: None,
            clipboard: None,
            game: None,
            live: Default::default(),
            sort: None,
            sort_files: sorting::FileRules::default(),
            sort_checked: None,
            startup: None,
            waker: None,
            settings: Default::default(),
            saving: None,
            lists: Default::default(),
            sessions: Default::default(),
            reports: Default::default(),
            answers: Default::default(),
            history: journal_writers(),
            hub: Default::default(),
            palette: Default::default(),
            images: Default::default(),
            opening: Vec::new(),
            mod_updates: Default::default(),
            downloads: crate::downloads::Downloads::new(std::sync::Arc::new(
                crate::downloads::Fake::instant(),
            )),
            logs: Default::default(),
            first_run: None,
            tour: Default::default(),
            wants_game: false,
            saves: Default::default(),
            stats: Default::default(),
            assistant: Default::default(),
            chat: Default::default(),
            mod_settings: Default::default(),
            timelapse: Default::default(),
            modpack: Default::default(),
            find: Default::default(),
            textures: Default::default(),
            updates: Default::default(),
            deps_cache: Default::default(),
            published_ids: Default::default(),
            dep_prompt: None,
            deps_dependents_expanded: false,
            demo_deps: false,
            hunt: None,
        }
    }

    pub fn restore_settings(&mut self, settings: crate::prefs::Settings) {
        self.logs.wrap_lines = settings.prefs.logs_wrap_lines;
        self.logs.wrap_trace = settings.prefs.logs_wrap_trace;
        self.settings = settings;
    }

    pub fn deps(&self) -> std::cell::Ref<'_, crate::deps::DepGraph> {
        self.deps_cache.borrow_mut().rebuild_if_stale(
            &self.mods,
            self.game.as_ref(),
            self.demo_deps,
        );
        std::cell::Ref::map(self.deps_cache.borrow(), |c| &c.graph)
    }

    /// The installed mods, read by `rimstack-core` exactly as the gpui app reads them.
    pub fn installed() -> Result<App, String> {
        App::installed_with(&rimstack_core::rimworld::paths::Overrides::from_env())
    }

    /// The installed game, found with `overrides` (the player's chosen folders) first.
    pub fn installed_with(
        overrides: &rimstack_core::rimworld::paths::Overrides,
    ) -> Result<App, String> {
        let started = std::time::Instant::now();
        Ok(Self::from_game(
            Game::read_with(overrides)?,
            started.elapsed(),
        ))
    }

    pub fn from_game(game: Game, elapsed: std::time::Duration) -> App {
        let library = &game.library;
        let source = rimstack_core::say!(
            "{} active, {} inactive, read in {} ms",
            library.active.len(),
            library.inactive.len(),
            elapsed.as_millis()
        );
        let mut mods = Mods::new(library.active.clone(), library.inactive.clone());
        mods.set_game(&library.game_version);
        let mut app = App::with(mods, source);
        app.game = Some(game);
        // Nor made-up settings files; `mod_settings::attach` gives a window the real folder.
        app.mod_settings = crate::mod_settings::ModSettings::at(crate::mod_settings::Source::Off);
        // Real mods never get made-up community data; `community::attach` picks the source.
        app.community = Default::default();
        // Nor made-up Workshop items; `workshop::attach` gives a window the real sources.
        app.workshop = crate::workshop::Workshop::new(crate::workshop::Mode::Off(
            rimstack_core::base::translate::named("The Workshop browser works only in the window")
                .into(),
        ));
        app
    }

    /// A mod by its shown name, its package ID, or `#<uid>` (for twins with one name).
    pub fn find(&self, name: &str) -> Option<u32> {
        if let Some(uid) = name
            .trim()
            .strip_prefix('#')
            .and_then(|n| n.parse::<u32>().ok())
        {
            return self
                .mods
                .get(uid)
                .filter(|_| !self.mods.is_pending(uid))
                .map(|_| uid);
        }
        let name = name.trim().to_lowercase();
        Side::ALL
            .into_iter()
            .flat_map(|side| self.mods.list(side).iter().copied())
            .filter(|&uid| !self.mods.is_pending(uid))
            .find(|&uid| {
                self.mods.get(uid).is_some_and(|m| {
                    m.name.to_lowercase() == name || (!m.id.is_empty() && m.id == name)
                })
            })
    }

    pub(crate) fn named(&self, name: &str) -> Result<u32, String> {
        self.find(name)
            .ok_or_else(|| tr!("No mod is named {}", format!("{name:?}")))
    }

    /// The next inactive mod Mod Swipe offers: the shown inactive rows, in order, less those
    /// skipped this round.
    pub fn swipe_next(&self) -> Option<u32> {
        self.swipe_queue().next()
    }

    pub fn swipe_left(&self) -> usize {
        self.swipe_queue().count()
    }

    fn swipe_queue(&self) -> impl Iterator<Item = u32> + '_ {
        self.mods
            .rows(Side::Inactive)
            .iter()
            .filter_map(|row| match row {
                Row::Mod(uid) if !self.skipped.contains(uid) => Some(*uid),
                _ => None,
            })
    }

    pub fn apply(&mut self, action: &Action) -> Result<(), String> {
        // Messages are worded as they're made, in the language the player chose.
        crate::language::install(self.settings.prefs.language.as_deref());
        let order = self.mods.list(Side::Active).to_vec();
        let said = self
            .run(action)
            .map(|m| self.with_mod_names(&m))
            .map_err(|m| self.with_mod_names(&m));
        let moved = order != self.mods.list(Side::Active);
        // The filter's words and marks that need the rest of the app follow every change.
        crate::inactive::sync(self);
        crate::selection::tidy(self);
        // The panel or the Settings tab may have just come into view, or the selection moved.
        crate::mod_settings::sync(self);
        crate::swipe::sync(self);
        // Looking at the messages doesn't add to them.
        if !matches!(action, Action::NoticesOpen | Action::NoticesClose) {
            match &said {
                Ok(said) => crate::shell::record(self, said, false, moved),
                Err(why) => crate::shell::record(self, why, true, moved),
            }
            if matches!(action, Action::Undo | Action::Redo)
                && let Some(newest) = self.shell.history.front_mut()
            {
                newest.offer = None;
            }
            // Muting a mod can be taken back from the message, as the load order can.
            if let (Action::HubMute { name, muted: true }, Ok(_)) = (action, &said)
                && let Some(newest) = self.shell.history.front_mut()
            {
                newest.offer = Some(Action::HubMute {
                    name: name.clone(),
                    muted: false,
                });
            }
        }
        self.notice = said?;
        Ok(())
    }

    /// A message with each `#<uid>` in it (how actions name mods) shown as the mod's name.
    pub(crate) fn with_mod_names(&self, said: &str) -> String {
        let mut out = String::with_capacity(said.len());
        let mut rest = said;
        while let Some(at) = rest.find('#') {
            out.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            let digits = after.bytes().take_while(u8::is_ascii_digit).count();
            let own = !out.ends_with(|c: char| c.is_alphanumeric());
            let name = after[..digits]
                .parse::<u32>()
                .ok()
                .filter(|_| own)
                .and_then(|u| self.mods.get(u));
            match name {
                Some(m) => out.push_str(&m.name),
                None => out.push('#'),
            }
            rest = match name {
                Some(_) => &after[digits..],
                None => after,
            };
        }
        out.push_str(rest);
        out
    }

    /// Runs one action. A confirmation (`crate::confirm`) runs the action it was asked for here.
    pub(crate) fn run(&mut self, action: &Action) -> Result<String, String> {
        // The load order before a sort, another list or the hunt is kept, to restore later.
        let before = crate::history::before(self, action);
        let said = self.run_one(action)?;
        crate::history::after(self, before);
        Ok(said)
    }

    fn run_one(&mut self, action: &Action) -> Result<String, String> {
        if self.updates.closing() {
            return Err(tr("The update installer is starting").into());
        }
        // Shown by a column, a place in the list isn't a place in the load order.
        if self.mods.active_by().is_some()
            && matches!(
                action,
                Action::Nudge { .. }
                    | Action::MoveBefore { .. }
                    | Action::MoveAfter { .. }
                    | Action::MoveModsBefore { .. }
            )
        {
            return Err(tr("Go back to load order to move mods.").into());
        }
        // A sort on show was worked out from the list as it was: a change to the list drops it.
        let edits = matches!(
            action,
            Action::Activate { .. }
                | Action::Deactivate { .. }
                | Action::Toggle { .. }
                | Action::ActivateWithRequirements { .. }
                | Action::DeactivateWithDependents { .. }
                | Action::DeactivateForce { .. }
                | Action::ActivateAllNeeded
                | Action::MoveBefore { .. }
                | Action::MoveAfter { .. }
                | Action::FixModIssues { .. }
                | Action::UserRuleFix { .. }
                | Action::Nudge { .. }
                | Action::ActivateMods { .. }
                | Action::DeactivateMods { .. }
                | Action::MoveModsBefore { .. }
                | Action::Undo
                | Action::Redo
                | Action::SwipeAdd
                | Action::Revert
        );
        if edits {
            self.sort = None;
            self.sort_files.offer = false;
        }
        Ok(match action {
            Action::Select { name } => {
                let uid = self.named(name)?;
                self.selected = Some(uid);
                self.deps_dependents_expanded = false;
                self.palette.reveal = self.mods.reveal(uid);
                tr!("Selected {}", name)
            }
            Action::SelectMods { .. }
            | Action::SelectAll { .. }
            | Action::SelectClear
            | Action::ActivateMods { .. }
            | Action::DeactivateMods { .. }
            | Action::SelectInvert { .. }
            | Action::MoveModsBefore { .. } => return crate::selection::run(self, action),
            Action::Activate { name } | Action::Deactivate { name } | Action::Toggle { name } => {
                let uid = self.named(name)?;
                let want = match action {
                    Action::Activate { .. } => Some(Side::Active),
                    Action::Deactivate { .. } => Some(Side::Inactive),
                    _ => None,
                };
                let now = self.mods.place(uid).map(|(s, _)| s);
                let to = want.unwrap_or_else(|| now.unwrap_or(Side::Inactive).other());
                if now == Some(to) {
                    return Ok(match to {
                        Side::Active => tr!("{} is already active", name),
                        Side::Inactive => tr!("{} is already inactive", name),
                    });
                }
                match to {
                    Side::Active => {
                        self.mods.move_to(uid, Side::Active, None);
                        self.selected = Some(uid);
                        let d = self.deps().of(uid).clone();
                        self.dep_prompt = if !d.inactive_pull_in.is_empty() {
                            Some(crate::deps::DepPrompt::NeedsInactive {
                                target: uid,
                                needed: d.inactive_pull_in,
                            })
                        } else if !d.incompatible_active.is_empty() {
                            Some(crate::deps::DepPrompt::ActiveClash {
                                target: uid,
                                clashes: d.incompatible_active,
                            })
                        } else if d.missing_count > 0 {
                            Some(crate::deps::DepPrompt::MissingDep {
                                target: uid,
                                missing: d
                                    .requires
                                    .iter()
                                    .filter(|r| r.status == crate::deps::ReqStatus::NotInstalled)
                                    .map(|r| r.name.clone())
                                    .collect(),
                            })
                        } else {
                            None
                        };
                        tr!("Added {} to the load order", name)
                    }
                    Side::Inactive => {
                        let dependents = self.deps().breaking_active_dependents(&self.mods, uid);
                        if !dependents.is_empty() {
                            self.selected = Some(uid);
                            let count = dependents.len();
                            self.dep_prompt = Some(crate::deps::DepPrompt::GuardDeactivate {
                                target: uid,
                                dependents,
                            });
                            return Ok(tr_count!(
                                count,
                                "{} is required by {} active mod: choose how to deactivate",
                                "{} is required by {} active mods: choose how to deactivate",
                                name,
                                count
                            ));
                        }
                        self.mods.move_to(uid, Side::Inactive, None);
                        self.selected = Some(uid);
                        self.dep_prompt = None;
                        tr!("Removed {} from the load order", name)
                    }
                }
            }
            Action::ActivateWithRequirements { name } => {
                let uid = self.named(name)?;
                let needed = self.deps().of(uid).inactive_pull_in.clone();
                let active = self.mods.place(uid).is_some_and(|(s, _)| s == Side::Active);
                let coalesce = matches!(
                    &self.dep_prompt,
                    Some(crate::deps::DepPrompt::NeedsInactive { target, .. }) if *target == uid
                );
                let mut seq = needed.clone();
                let before = if active {
                    Some(uid)
                } else {
                    seq.push(uid);
                    None
                };
                let changed = self.mods.activate_many_before(&seq, before, true, coalesce);
                self.selected = Some(uid);
                self.dep_prompt = None;
                if !changed {
                    return Ok(tr!("{} already has all requirements active", name));
                }
                if needed.is_empty() {
                    tr!("Added {} to the load order", name)
                } else {
                    let n = needed.len();
                    tr_count!(
                        n,
                        "Activated {} + {} requirement",
                        "Activated {} + {} requirements",
                        name,
                        n
                    )
                }
            }
            Action::DeactivateWithDependents { name } => {
                let uid = self.named(name)?;
                let mut all = self.deps().breaking_active_dependents(&self.mods, uid);
                all.push(uid);
                let count = all.len().saturating_sub(1);
                self.mods.deactivate_many(&all);
                self.selected = Some(uid);
                self.dep_prompt = None;
                if count == 0 {
                    tr!("Removed {} from the load order", name)
                } else {
                    tr_count!(
                        count,
                        "Removed {} and {} dependent",
                        "Removed {} and {} dependents",
                        name,
                        count
                    )
                }
            }
            Action::DeactivateForce { name } => {
                let uid = self.named(name)?;
                let active = self.mods.place(uid).is_some_and(|(s, _)| s == Side::Active);
                self.dep_prompt = None;
                if !active {
                    return Ok(tr!("{} is already inactive", name));
                }
                self.mods.move_to(uid, Side::Inactive, None);
                self.selected = Some(uid);
                tr!("Removed {} from the load order", name)
            }
            Action::ActivateAllNeeded => {
                let needed = self.deps().all_needed_inactive(&self.mods);
                if needed.is_empty() {
                    self.dep_prompt = None;
                    return Ok(tr("All requirements of active mods are already active").into());
                }
                let n = needed.len();
                let prior = self.mods.undo_len();
                self.mods.activate_many_before(&needed, None, false, false);
                let mut fix_pairs = Vec::new();
                {
                    let g = self.deps();
                    for &req_uid in &needed {
                        if let Some((Side::Active, rp)) = self.mods.place(req_uid) {
                            let earliest_dep = g
                                .of(req_uid)
                                .required_by_active
                                .iter()
                                .filter_map(|&(du, _)| {
                                    self.mods
                                        .place(du)
                                        .and_then(|(s, p)| (s == Side::Active).then_some((du, p)))
                                })
                                .min_by_key(|&(_, p)| p);
                            if let Some((du, dp)) = earliest_dep
                                && rp > dp
                            {
                                fix_pairs.push((req_uid, du));
                            }
                        }
                    }
                }
                for (req_uid, dep_uid) in fix_pairs {
                    self.mods.move_to(req_uid, Side::Active, Some(dep_uid));
                }
                self.mods.squash_undo_since(prior);
                self.dep_prompt = None;
                tr_n!(n, "Activated {} needed mod", "Activated {} needed mods")
            }
            Action::MoveBefore { name, before } => {
                let (uid, target) = (self.named(name)?, self.named(before)?);
                if !self.mods.move_to(uid, Side::Active, Some(target)) {
                    return Err(tr!("{} is already there", name));
                }
                self.selected = Some(uid);
                self.dep_prompt = None;
                tr!("Moved {} before {}", name, before)
            }
            Action::MoveAfter { name, after } => {
                let (uid, target) = (self.named(name)?, self.named(after)?);
                if !self.mods.move_after(uid, target) {
                    return Err(tr!("{} already loads after {}", name, after));
                }
                self.selected = Some(uid);
                self.dep_prompt = None;
                tr!("Moved {} after {}", name, after)
            }
            Action::FixModIssues { name } => {
                let uid = self.named(name)?;
                let d = self.deps().of(uid).clone();
                let coalesce = matches!(
                    &self.dep_prompt,
                    Some(crate::deps::DepPrompt::NeedsInactive { target, .. }) if *target == uid
                );
                let base_len = if coalesce && self.mods.undo_len() > 0 {
                    self.mods.undo_len() - 1
                } else {
                    self.mods.undo_len()
                };
                let mut changed = false;
                if !d.inactive_pull_in.is_empty() {
                    let active = self.mods.place(uid).is_some_and(|(s, _)| s == Side::Active);
                    let mut seq = d.inactive_pull_in.clone();
                    let before = if active {
                        Some(uid)
                    } else {
                        seq.push(uid);
                        None
                    };
                    changed |= self.mods.activate_many_before(&seq, before, true, coalesce);
                }
                let mut latest_prereq: Option<(u32, usize)> = None;
                for req in &d.requires {
                    if let crate::deps::ReqStatus::OutOfOrder { at } = req.status
                        && let Some(ru) = req.uid
                        && latest_prereq.is_none_or(|(_, best)| at > best)
                    {
                        latest_prereq = Some((ru, at));
                    }
                }
                for rule in &d.rules {
                    if rule.broken
                        && rule.load_after
                        && let Some(pos) = rule.other_pos
                        && latest_prereq.is_none_or(|(_, best)| pos > best)
                    {
                        latest_prereq = Some((rule.other_uid, pos));
                    }
                }
                if let Some((after_uid, _)) = latest_prereq {
                    changed |= self.mods.move_after(uid, after_uid);
                }
                let earliest_successor = d
                    .rules
                    .iter()
                    .filter(|r| r.broken && !r.load_after)
                    .filter_map(|r| r.other_pos.map(|p| (r.other_uid, p)))
                    .min_by_key(|&(_, p)| p);
                if let Some((before_uid, _)) = earliest_successor
                    && let (Some((Side::Active, np)), Some((Side::Active, tp))) =
                        (self.mods.place(uid), self.mods.place(before_uid))
                    && np > tp
                {
                    changed |= self.mods.move_to(uid, Side::Active, Some(before_uid));
                }
                if !changed {
                    return Ok(tr!("No automatic fixes needed for {}", name));
                }
                self.mods.squash_undo_since(base_len);
                self.selected = Some(uid);
                self.dep_prompt = None;
                tr!("Fixed dependency and order issues for {}", name)
            }
            Action::FindDependency { package_id } => {
                self.clipboard = Some(package_id.clone());
                self.downloads.paste = TextEdit::new(package_id.as_str());
                self.show(Screen::Downloads);
                self.downloads.section = crate::downloads::Section::Queue;
                tr!("Copied {} and opened Downloads", package_id)
            }
            Action::SelectRelated { by } => {
                let sel = self.selected.ok_or(tr("Select a mod first"))?;
                let related = self.deps().related_uids(sel);
                if related.is_empty() {
                    return Err(tr("Selected mod has no installed dependencies or clashes").into());
                }
                let target = if *by < 0 {
                    related[related.len() - 1]
                } else {
                    related[0]
                };
                self.deps_dependents_expanded = false;
                crate::palette::go_to(self, target)?;
                let label = self.mods.get(target).map_or("", |m| m.name.as_str());
                tr!("Selected related mod {}", label)
            }
            Action::DismissPrompt => {
                self.dep_prompt = None;
                tr("Dismissed prompt").into()
            }
            Action::DepsDependentsToggle => {
                self.deps_dependents_expanded = !self.deps_dependents_expanded;
                if self.deps_dependents_expanded {
                    tr("Showing all active dependents").into()
                } else {
                    tr("Showing top active dependents").into()
                }
            }
            Action::Nudge { name, by } => {
                let uid = self.named(name)?;
                if !self.mods.nudge(uid, *by) {
                    return Err(tr!("{} can't move further", name));
                }
                if *by < 0 {
                    tr!("Moved {} up", name)
                } else {
                    tr!("Moved {} down", name)
                }
            }
            Action::ShowFiltered { text } => {
                self.show(Screen::Mods);
                return self.run(&Action::Filter { text: text.clone() });
            }
            Action::ModsReread => return crate::live::reread(self),
            Action::SaveBackUp => return crate::play::back_up_newest(self),
            Action::Filter { text } => {
                crate::filter::set(self, text);
                tr!(
                    "{} active and {} inactive mods match",
                    self.mods.matched(Side::Active),
                    self.mods.matched(Side::Inactive)
                )
            }
            Action::Undo => {
                if !self.mods.undo() {
                    return Err(tr("Nothing to undo").into());
                }
                self.lists.pending_add = None;
                self.dep_prompt = None;
                tr("Undone").into()
            }
            Action::Redo => {
                if !self.mods.redo() {
                    return Err(tr("Nothing to redo").into());
                }
                self.dep_prompt = None;
                tr("Redone").into()
            }
            Action::Preset { preset } => {
                self.show(Screen::Mods);
                self.set_layout(preset.layout());
                tr!("{} layout", tr(preset.label()))
            }
            Action::LayoutStyle { preset } => {
                self.show(Screen::Mods);
                let prefs = &mut self.settings.prefs;
                if !prefs.simple_workspace {
                    prefs.nav = preset.nav();
                    prefs.mod_rows = preset.rows();
                    let shown = preset.columns();
                    for column in crate::prefs::ModColumn::ALL {
                        prefs.set_column(column, shown.contains(&column));
                    }
                }
                self.settings.changed();
                self.set_layout(preset.layout());
                tr!("{} look", tr(preset.label()))
            }
            Action::WorkspaceMode { simple } => {
                let prefs = &mut self.settings.prefs;
                if prefs.simple_workspace == *simple {
                    return Ok(tr(if *simple {
                        "Simple workspace is already applied"
                    } else {
                        "Advanced workspace is already applied"
                    })
                    .into());
                }
                if *simple {
                    prefs.advanced_workspace = Some(crate::prefs::AdvancedWorkspace {
                        hidden_columns: prefs.hidden_columns.clone(),
                        added_columns: prefs.added_columns.clone(),
                    });
                    for column in crate::prefs::ModColumn::ALL {
                        prefs.set_column(column, column == crate::prefs::ModColumn::Dependencies);
                    }
                } else if let Some(saved) = prefs.advanced_workspace.take() {
                    prefs.hidden_columns = saved.hidden_columns;
                    prefs.added_columns = saved.added_columns;
                }
                prefs.simple_workspace = *simple;
                self.settings.changed();
                tr(if *simple {
                    "Simple workspace applied"
                } else {
                    "Advanced workspace applied"
                })
                .into()
            }
            Action::ListsSection { section } => {
                self.lists.section = *section;
                String::new()
            }
            Action::ScreenBack => {
                let target = self.screen_history.pop().unwrap_or(Screen::Mods);
                let depth = self.screen_history.len();
                let result = self.run(&Action::Screen { screen: target });
                self.screen_history.truncate(depth);
                return result;
            }
            Action::Screen { screen } => {
                self.hub.view.sources_open = false;
                self.reports.queue_open = false;
                self.show(*screen);
                if *screen == Screen::Saves {
                    crate::saves::wanted(self);
                }
                if *screen == Screen::Stats {
                    crate::stats::wanted(self);
                }
                if *screen == Screen::Workshop {
                    crate::workshop::wanted(self);
                }
                if *screen == Screen::Textures {
                    crate::textures::wanted(self);
                }
                if *screen == Screen::Timelapse {
                    crate::timelapse::wanted(self);
                }
                tr!("{} tab", tr(screen.title()))
            }
            Action::Open { panel } => {
                if self.layout.contains(panel) {
                    return Ok(tr!("{} is already open", tr(panel.title())));
                }
                self.layout.dock_at_root(*panel, DockEdge::Right, 0.3);
                self.layout_changed();
                tr!("Opened {}", tr(panel.title()))
            }
            // The survey isn't kept in the tray: closing it is cancelling it.
            Action::Close {
                panel: Panel::Survey,
            } => return crate::session::run(self, &Action::SurveyCancel),
            Action::Close { panel } => {
                if !self.layout.remove(panel) {
                    return Err(tr!("{} is not open", tr(panel.title())));
                }
                self.layout_changed();
                tr!("Closed {}; it waits in the tray above", tr(panel.title()))
            }
            Action::Dock {
                panel,
                target,
                edge,
            } => {
                let drop = match target {
                    Some(t) => DockDropTarget::Leaf {
                        pane: *t,
                        edge: *edge,
                    },
                    None => DockDropTarget::Outer(*edge),
                };
                self.drop_panel(*panel, &drop)?
            }
            Action::Maximize { panel } => {
                if !self.layout.toggle_maximize(*panel) {
                    self.layout_changed();
                    return Ok(tr!("Restored {}", tr(panel.title())));
                }
                self.layout_changed();
                tr!(
                    "{} fills the window; double-click its title to restore",
                    tr(panel.title())
                )
            }
            Action::Restore => {
                self.layout.restore().ok_or(tr("Nothing is maximized"))?;
                self.layout_changed();
                tr("Restored the layout").into()
            }
            Action::SwipeSkip => {
                let uid = self.swipe_next().ok_or(tr("Nothing left to swipe"))?;
                self.skipped.insert(uid);
                self.selected = self.swipe_next().or(Some(uid));
                tr!(
                    "Skipped {}",
                    self.mods.get(uid).map_or("", |m| m.name.as_str())
                )
            }
            Action::SwipeAdd => {
                let uid = self.swipe_next().ok_or(tr("Nothing left to swipe"))?;
                self.mods.move_to(uid, Side::Active, None);
                self.swipe.added += 1;
                self.selected = self.swipe_next().or(Some(uid));
                tr!(
                    "Added {} to the load order",
                    self.mods.get(uid).map_or("", |m| m.name.as_str())
                )
            }
            Action::Save => return self.save(),
            Action::EarlierRestore { .. } | Action::HistoryTakeBack { .. } => {
                return crate::history::run(self, action);
            }
            Action::HubRead { .. }
            | Action::HubReadAll
            | Action::HubWorkshop { .. }
            | Action::HubScope { .. }
            | Action::HubSources { .. }
            | Action::HubUnreadOnly { .. }
            | Action::HubSince { .. }
            | Action::HubMore { .. }
            | Action::HubOpen { .. }
            | Action::HubMute { .. }
            | Action::HubMutedList { .. }
            | Action::HubSourcesMenu { .. }
            | Action::HubSuggestions { .. }
            | Action::HubRefresh { .. }
            | Action::HubUpdate { .. }
            | Action::HubGitReleases { .. }
            | Action::HubGitReleasesWorkshop { .. }
            | Action::HubNews { .. }
            | Action::HubCopy { .. }
            | Action::HubForget => return crate::hub::run(self, action),
            Action::UseOutsideOrder => return crate::live::resolve(self, true),
            Action::KeepMyOrder => return crate::live::resolve(self, false),
            Action::Revert => {
                if !self.mods.revert() {
                    return Err(tr("Nothing to revert: the load order is as saved").into());
                }
                self.dep_prompt = None;
                tr("Back to the saved load order (undo takes it back)").into()
            }
            Action::Sort | Action::SortPreview => {
                self.show(Screen::Mods);
                let scan = self
                    .game
                    .as_ref()
                    .and_then(|g| sorting::Scan::of(&self.mods, g));
                let rules = self
                    .sort_files
                    .for_order(scan.as_ref(), self.mods.list(Side::Active));
                if let Some(scan) = scan {
                    self.check_sort_files(scan, true)?;
                }
                let preview = self.plan_sort(&rules);
                if matches!(action, Action::SortPreview) {
                    self.show_sort(preview)
                } else {
                    self.sort = None;
                    self.sort_files.offer = false;
                    self.keep_sort(preview)
                }
            }
            Action::SortApply => {
                let preview = self.sort.take().ok_or(tr("No sort on show"))?;
                self.keep_sort(preview)
            }
            Action::SortCancel => {
                self.sort.take().ok_or(tr("No sort on show"))?;
                if self.layout.contains(&Panel::Sort) {
                    self.layout.remove(&Panel::Sort);
                }
                tr("Sort dropped: nothing moved").into()
            }
            Action::SetupExport {
                name,
                include_theme,
            } => {
                let code =
                    crate::setups::Setup::of(self, name.as_deref().unwrap_or(""), *include_theme)
                        .encode();
                self.clipboard = Some(code);
                return Ok(
                    tr("Copied your setup code: paste it anywhere to share this layout").into(),
                );
            }
            Action::SetupImport {
                text,
                include_theme,
            } => {
                let setup = crate::setups::decode(text)?;
                return crate::setups::apply(self, setup, *include_theme);
            }
            Action::SetupUndo => return crate::setups::undo(self),
            Action::Customize
            | Action::CustomizeDone
            | Action::CustomizeCancel
            | Action::StartupPage { .. }
            | Action::Navigation { .. }
            | Action::PatchHints { .. }
            | Action::ModRows { .. }
            | Action::ModColumn { .. }
            | Action::WorkshopDestination { .. }
            | Action::Inspect { .. }
            | Action::DetailsTab { .. }
            | Action::IssueStep { .. }
            | Action::IgnoreAdvisories { .. }
            | Action::IssuesAdvisoriesToggle
            | Action::CollapseAll { .. }
            | Action::LogsShowInMods
            | Action::LogsGoToMod { .. }
            | Action::LogsCopyTrace => return crate::workbench::run(self, action),
            Action::Play => return crate::before_play::press(self),
            Action::VersionsOptIn { .. }
            | Action::VersionSnapshot { .. }
            | Action::VersionRestore { .. }
            | Action::VersionRestoreConfirm { .. }
            | Action::VersionRestoreCancel
            | Action::VersionRestoreUndo { .. }
            | Action::VersionDelete { .. } => return crate::versions::run(self, action),
            Action::ResumeSave { file } => return crate::play::resume(self, file),
            Action::PlayForce => return crate::before_play::force(self),
            Action::PlayClose
            | Action::PlaySave
            | Action::PlaySort
            | Action::PlayProblems
            | Action::LaunchDirectly { .. }
            | Action::LaunchArguments { .. }
            | Action::GameResetUseLast
            | Action::GameResetUseFile => return crate::before_play::run(self, action),
            Action::SwipeRestart => {
                self.skipped.clear();
                self.swipe.added = 0;
                tr("Mod Swipe starts over").into()
            }
            Action::ListSnapshot
            | Action::ListSave { .. }
            | Action::ListLoad { .. }
            | Action::ListDelete { .. }
            | Action::ListRename { .. }
            | Action::ListExport { .. }
            | Action::ListAdd { .. }
            | Action::ListImport { .. }
            | Action::ListOpenFile { .. }
            | Action::ListSaveFile { .. }
            | Action::ListAddToOrder { .. }
            | Action::ListQueueMissing
            | Action::ListPendingDismiss
            | Action::ListNew { .. } => return crate::lists::run(self, action),
            Action::SwipePhoto { .. } => return crate::swipe::run(self, action),
            Action::SteamCmdAsk
            | Action::SteamCmdCancel
            | Action::SteamCmdInstall
            | Action::SteamCmdHelp => return crate::steamcmd::run(self, action),
            Action::RentryAsk
            | Action::RentryCancel
            | Action::RentryPublish
            | Action::RentryCopy { .. }
            | Action::RentryDismiss => return crate::rentry::run(self, action),
            Action::ListCompare { .. }
            | Action::ListCompareClose
            | Action::ListCompareShowAll { .. }
            | Action::ListReference { .. } => return crate::reference::run(self, action),
            Action::ActiveOrder { .. }
            | Action::ModColumnWidth { .. }
            | Action::ModColumnsReset => return crate::columns::run(self, action),
            Action::InactiveOrder { .. }
            | Action::NewSeen
            | Action::FilterRemove { .. }
            | Action::NewShow { .. }
            | Action::NewActivate => {
                return crate::inactive::run(self, action);
            }
            Action::PaletteOpen { .. } | Action::PaletteClose | Action::PaletteRun { .. } => {
                return crate::palette::run(self, action);
            }
            Action::OpenFolder { name } => return self.open_folder(self.named(name)?),
            Action::OpenWorkshop { name } => return self.open_workshop(self.named(name)?),
            Action::CopyToLocal { .. }
            | Action::CopyToLocalConfirm { .. }
            | Action::CopyToLocalCancel => return crate::local_copy::run(self, action),
            Action::ChangedOpen
            | Action::ChangedFilter { .. }
            | Action::ChangedPage { .. }
            | Action::ChangedShow { .. }
            | Action::ChangedOpenNotes { .. }
            | Action::ChangedFetchNotes => return crate::mod_updates::run(self, action),
            Action::ModUpdatesOpen => {
                self.show(Screen::Downloads);
                return crate::downloads::run(
                    self,
                    &Action::DownloadsSection {
                        section: crate::downloads::Section::Updates,
                    },
                );
            }
            Action::ModUpdatesCheck
            | Action::ModUpdatesAuto { .. }
            | Action::ModUpdatesEvery { .. }
            | Action::ModUpdate { .. }
            | Action::ModUpdateAll
            | Action::ModUpdateGroup { .. }
            | Action::ModUpdatesTrack
            | Action::ModUpdatesFold { .. }
            | Action::ModUpdatesStartSteam
            | Action::ModUpdatesShow { .. } => {
                return crate::mod_updates::remote::run(self, action);
            }
            Action::DownloadsPaste { .. }
            | Action::DownloadsSubscribe { .. }
            | Action::AddRequirements { .. }
            | Action::ReplacementAdd { .. }
            | Action::ReplacementShow { .. }
            | Action::DownloadsStart
            | Action::DownloadsRetry { .. }
            | Action::DownloadsCancel { .. }
            | Action::DownloadsClearFinished
            | Action::DownloadsSection { .. } => return crate::downloads::run(self, action),
            Action::LanguageSet { locale } => {
                let language = crate::language::find(locale).ok_or_else(|| {
                    tr!(
                        "{} isn't translated into \"{}\"",
                        crate::brand::NAME,
                        locale
                    )
                })?;
                self.settings.prefs.language = Some(language.locale.to_owned());
                self.settings.changed();
                // Said in the language just picked, which the next frame shows.
                format!("{}: {}", language.word("Language"), language.name)
            }
            Action::SettingsPage { .. }
            | Action::SettingsFind { .. }
            | Action::SettingsReset { .. }
            | Action::LaunchWayReset
            | Action::VersionWarnings { .. }
            | Action::HighContrast { .. }
            | Action::FontPicker { .. }
            | Action::FontSet { .. }
            | Action::FilteredOut { .. }
            | Action::LogsKept { .. }
            | Action::SettingsFolderOpen { .. }
            | Action::GameVerify
            | Action::ModSettingsAsideAsk
            | Action::ModSettingsAside
            | Action::ModSettingsAsideCancel
            | Action::OriginalListUse => return crate::settings_screen::run(self, action),
            Action::ThemeSet { theme } => self.settings.set_theme(*theme)?,
            Action::TextSize { scale } => self.settings.set_text_scale(*scale)?,
            Action::UiScale { scale } => self.settings.set_ui_scale(*scale)?,
            Action::ReduceMotion { on } => self.settings.set_reduce_motion(*on),
            Action::SidebarCompact { on } => self.settings.set_rail_compact(*on),
            // Settings is a tab of its own (the gear), so it's a place to go, not a rearrangement.
            Action::SettingsOpen => {
                self.show(Screen::Settings);
                if !self.layout.contains(&Panel::Settings) {
                    self.layout = Screen::Settings.default_layout();
                    self.layout_changed();
                }
                crate::settings_screen::probe(self);
                tr!("Settings: {}", tr(self.options.page.label()))
            }
            Action::LogsOpen { path } => match path {
                Some(path) => {
                    self.open_log(crate::logs::Source::File(PathBuf::from(path)), None)?
                }
                None if self.game.is_some() => self.pick_log(crate::launches::Pick::Last)?,
                None => {
                    return Err(tr(
                        "These are made-up mods with no game log: give a path, or try a sample log",
                    )
                    .into());
                }
            },
            Action::LogsPick { log } => self.pick_log(*log)?,
            Action::LogsWrapTrace { .. }
            | Action::LogsWrapLines { .. }
            | Action::LogsCopySelection
            | Action::LogsClearSelection
            | Action::LogsFilterErrors { .. }
            | Action::LogsToggleRun { .. }
            | Action::LogsSelectMod { .. }
            | Action::LogsSinceList { .. }
            | Action::LogsUseList { .. }
            | Action::LogsReread
            | Action::LogsOpenFile
            | Action::LogsCopyPath
            | Action::LogsCopyLine { .. }
            | Action::LogsLineMenu { .. }
            | Action::LogsListFold { .. } => return crate::logs::run(self, action),
            Action::LogsGenerate { lines } => {
                let mods = self
                    .mods
                    .list(Side::Active)
                    .iter()
                    .filter_map(|&u| self.mods.get(u))
                    .map(|m| m.name.clone())
                    .take(24)
                    .collect();
                let lines = (*lines).clamp(1, 2_000_000);
                self.logs.sample_lines = lines;
                let active = crate::logs::ids_now(self);
                self.open_log(
                    crate::logs::Source::Sample {
                        lines,
                        mods,
                        active,
                    },
                    Some(crate::launches::Pick::Last),
                )?
            }
            Action::LogsFilter { text } => self.logs.filter_by(text, self.waker.as_ref()),
            Action::LogsPin { on } => self.logs.pin(*on)?,
            Action::LogsHistory => {
                let shown = self
                    .logs
                    .history_open
                    .unwrap_or(!crate::ui::atlas::narrow(self));
                self.logs.history_open = Some(!shown);
                String::new()
            }
            Action::LogsPage { page } => {
                if *page != crate::logs::Page::Raw
                    && let Some(query) = self.logs.return_filter.take()
                {
                    self.logs.filter_by(&query, self.waker.as_ref());
                }
                self.logs.page = *page;
                String::new()
            }
            Action::LogsSource => {
                let line = self
                    .logs
                    .loaded
                    .as_ref()
                    .filter(|_| self.logs.record_shown().is_none())
                    .and_then(|l| l.groups.get(self.logs.group?))
                    .ok_or_else(|| tr("Select a problem to read it whole"))?
                    .line;
                self.logs
                    .return_filter
                    .get_or_insert_with(|| self.logs.filter.text.clone());
                self.logs.filter_by("", None);
                self.logs.page = crate::logs::Page::Raw;
                self.logs.select_line_with(line + 1, Default::default())?
            }
            Action::LogsSelectGroup { at } => self.logs.select_group(*at)?,
            Action::LogsSelectLine { line, how } => self.logs.select_line_with(*line, *how)?,
            Action::LogsSelectRange { from, to } => self.logs.select_range(*from, *to)?,
            Action::LogsView { view } => self.logs.set_view(*view)?,
            Action::LogsOnlyMod { name } => self.logs.only_mod(name.clone())?,
            Action::LogsEveryMod => self.logs.every_mod(),
            Action::FirstRunShow { step } => crate::first_run::show(self, *step),
            Action::FirstRunStep { step } => crate::first_run::step(self, *step)?,
            Action::FirstRunFolder { folder, path } => {
                crate::first_run::folder(self, *folder, path.clone())?
            }
            Action::FirstRunStart => crate::first_run::start(self)?,
            Action::TourStart => crate::tour::start(self)?,
            Action::TourStep { to } => crate::tour::step(self, *to)?,
            Action::TourSkip => crate::tour::skip(self)?,
            Action::TourDone => crate::tour::done(self)?,
            Action::SettingsClose => {
                if self.screen != Screen::Settings {
                    return Err(tr("Settings is not open").into());
                }
                self.run(&Action::ScreenBack)?;
                tr("Closed Settings").into()
            }
            Action::HuntStart
            | Action::HuntAnswer { .. }
            | Action::HuntCancel
            | Action::HuntDropFound
            | Action::HuntOpenBackups => return crate::hunt::run(self, action),
            Action::FindQuery { .. }
            | Action::FindStart { .. }
            | Action::FindCancel
            | Action::FindWhere { .. }
            | Action::FindSwitch { .. }
            | Action::FindTypes { .. }
            | Action::FindPreviewQuery { .. }
            | Action::FindFilter { .. }
            | Action::FindPick { .. }
            | Action::FindSelect { .. }
            | Action::FindStep { .. }
            | Action::FindFold { .. }
            | Action::FindOpenResult
            | Action::FindOpenFolder
            | Action::FindShowInMods
            | Action::FindCopyLine
            | Action::FindCopyPath
            | Action::FindPreviewStep { .. }
            | Action::FindPreviewWrap { .. }
            | Action::FindSide { .. }
            | Action::FindRecent { .. }
            | Action::FindShowMods => return crate::find::run(self, action),
            Action::UpdateChannel { .. }
            | Action::UpdateEvery { .. }
            | Action::UpdateAuto { .. }
            | Action::UpdateCheck
            | Action::UpdateInstall
            | Action::UpdateDismiss => return crate::update_actions::run(self, action),
            Action::SavesGallery { .. }
            | Action::SavesOpenMap { .. }
            | Action::SavesRead
            | Action::SavesSelect { .. }
            | Action::SavesFilter { .. }
            | Action::SavesFolder { .. }
            | Action::SavesShowAll { .. }
            | Action::SavesOverview
            | Action::SavesUseList { .. }
            | Action::SavesKeepList { .. }
            | Action::SavesOpenFolder
            | Action::SavesOpenVersions { .. }
            | Action::SavesOpenBackups => return crate::saves::run(self, action),
            Action::StatsRead
            | Action::StatsStop
            | Action::StatsSelect { .. }
            | Action::StatsExcludeWorld { .. }
            | Action::StatsExcludeSave { .. }
            | Action::StatsShowExcluded { .. }
            | Action::StatsShowAllSaves { .. }
            | Action::StatsAllMods { .. }
            | Action::StatsShowMod { .. } => return crate::stats::run(self, action),
            Action::TimelapseScan
            | Action::TimelapseGet
            | Action::TimelapsePreset { .. }
            | Action::TimelapseField { .. }
            | Action::TimelapseFramesFolder { .. }
            | Action::TimelapseOpenFramesFolder
            | Action::TimelapseApply
            | Action::TimelapseKeepReloaded { .. }
            | Action::TimelapseIncludeManual { .. }
            | Action::TimelapseNew { .. }
            | Action::TimelapseOpen { .. }
            | Action::TimelapseClose
            | Action::TimelapseRenameStart
            | Action::TimelapseRenameSave
            | Action::TimelapseRenameCancel
            | Action::TimelapseProject { .. }
            | Action::TimelapseRenderPreset { .. }
            | Action::TimelapseEdit { .. }
            | Action::TimelapseLeaveOut { .. }
            | Action::TimelapseSeek { .. }
            | Action::TimelapseStep { .. }
            | Action::TimelapseFocus { .. }
            | Action::TimelapsePlay { .. }
            | Action::TimelapseLoop { .. }
            | Action::TimelapsePrepare
            | Action::TimelapsePrepareCancel
            | Action::TimelapseFfmpegFind
            | Action::TimelapseFfmpegPath { .. }
            | Action::TimelapseFfmpegGet
            | Action::TimelapseFfmpegCancel
            | Action::TimelapseFfmpegRemove
            | Action::TimelapseOut { .. }
            | Action::TimelapseExport
            | Action::TimelapseExportCancel
            | Action::TimelapseMadeOpen
            | Action::TimelapseMadeShow => {
                return crate::timelapse::run(self, action);
            }
            Action::ModSettingsScan
            | Action::ModSettingsFilter { .. }
            | Action::ModSettingsShow { .. }
            | Action::ModSettingsOpenFolder
            | Action::ModSettingsCopyPath { .. }
            | Action::ModSettingsSetAsideAsk { .. }
            | Action::ModSettingsSearch { .. }
            | Action::ModSettingsOpen { .. }
            | Action::ModSettingsEdit { .. }
            | Action::ModSettingsField { .. }
            | Action::ModSettingsResetField { .. }
            | Action::ModSettingsAddItem { .. }
            | Action::ModSettingsRemoveItem { .. }
            | Action::ModSettingsOnlyChanged { .. }
            | Action::ModSettingsRawToggle
            | Action::ModSettingsDiscard
            | Action::ModSettingsSave
            | Action::ModSettingsSetAside { .. } => {
                return crate::mod_settings::run(self, action);
            }
            Action::ProfileCapture { .. }
            | Action::ProfileReview { .. }
            | Action::ProfileStore
            | Action::ModpackExportAsk
            | Action::ModpackDraftEdit { .. }
            | Action::ModpackDraftSave
            | Action::ModpackDraftOpen { .. }
            | Action::ModpackDraftRefresh
            | Action::ModpackExportToggle { .. }
            | Action::ModpackExportMod { .. }
            | Action::ModpackExportMods { .. }
            | Action::ModpackExportCancel
            | Action::ModpackExportTo { .. }
            | Action::ModpackImportFrom { .. }
            | Action::ModpackImportToggle { .. }
            | Action::ModpackMissingToggle { .. }
            | Action::ModpackGetMissing
            | Action::ModpackCopyLinks
            | Action::ModpackImportCancel
            | Action::ModpackImportConfirm => return crate::modpack::flow::run(self, action),
            Action::ReportsAsk { .. }
            | Action::SurveyOpen
            | Action::SurveyNow
            | Action::SurveyDismiss { .. }
            | Action::SurveyCancel
            | Action::SurveyAnswer { .. }
            | Action::SurveyShowAll
            | Action::SurveySearch { .. } => {
                return crate::session::run(self, action);
            }
            Action::ReportsNote
            | Action::ReportsUrl { .. }
            | Action::SurveyPreview
            | Action::SurveyBack
            | Action::SurveySend
            | Action::AnswersQueue { .. }
            | Action::AnswersQueueClear
            | Action::ReportsForgetInstall { .. }
            | Action::ReportsInstallHash { .. } => return crate::reports::run(self, action),
            Action::AnswersOpen
            | Action::ModAnswer { .. }
            | Action::AnswersSearch { .. }
            | Action::AnswersFilter { .. }
            | Action::AnswersSort { .. } => return crate::answers::run(self, action),
            Action::CommunityFetch
            | Action::DatabaseToggle { .. }
            | Action::ReplacementOpen { .. }
            | Action::ReplacementIgnore { .. } => {
                return crate::community::run(self, action);
            }
            Action::UserRuleAdd { .. }
            | Action::UserRuleRemove { .. }
            | Action::UserRulePick { .. }
            | Action::UserRuleFix { .. }
            | Action::UserRulesImport => return crate::yours::run(self, action),
            Action::RimSortTagsImport => return crate::rimsort_tags::run(self),
            Action::RimSortTagsUndo => return crate::rimsort_tags::undo(self),
            Action::LatestFetch { .. } => return crate::latest::run(self, action),
            Action::DetailsFiling { open } => {
                self.facts.filing = *open;
                if *open {
                    tr("Pick the category it is filed under").into()
                } else {
                    tr("Category choices closed").into()
                }
            }
            Action::ModColour { .. }
            | Action::ModGroupAsk { .. }
            | Action::ModGroup { .. }
            | Action::ModGroupCancel
            | Action::NoteSet { .. }
            | Action::NoteEdit { .. }
            | Action::NoteCancel
            | Action::ModUntag { .. }
            | Action::ModVersionIgnore { .. }
            | Action::TagTakeOff { .. }
            | Action::WarnAgain { .. } => {
                return crate::notes::run(self, action);
            }
            Action::ModMenu { .. }
            | Action::TagMenu { .. }
            | Action::TagFold { .. }
            | Action::OpenLink { .. }
            | Action::ModOpenPage { .. }
            | Action::ModWorkshopPage { .. }
            | Action::ModCopy { .. }
            | Action::ModGitPage { .. }
            | Action::ModGitUpdate { .. }
            | Action::ShortcutsOpen
            | Action::ShortcutsClose
            | Action::ModColumnMove { .. } => return crate::mod_menu::run(self, action),
            Action::AssistantApprove { .. }
            | Action::AssistantApproveOnly { .. }
            | Action::AssistantDismiss { .. }
            | Action::AssistantView { .. } => return crate::assistant::run(self, action),
            Action::AssistantUse { .. }
            | Action::AssistantSwitch
            | Action::AssistantConsent { .. }
            | Action::AssistantUrl { .. }
            | Action::AssistantModel { .. }
            | Action::AssistantSetKey { .. }
            | Action::AssistantForgetKey
            | Action::AssistantAsk { .. }
            | Action::AssistantStop
            | Action::AssistantNew
            | Action::AssistantRemove { .. }
            | Action::AssistantDetach { .. }
            | Action::AssistantHistory { .. }
            | Action::AssistantForgetHistory
            | Action::AssistantLaunch
            | Action::AssistantPreview { .. }
            | Action::AssistantRetry
            | Action::AssistantSteps { .. }
            | Action::AssistantAskAbout { .. }
            | Action::AssistantReviewMode { .. }
            | Action::AssistantReviewNow
            | Action::AssistantReviewsPerDay { .. }
            | Action::AssistantFloat { .. }
            | Action::AssistantFloatSize { .. }
            | Action::AssistantBubbleCorner { .. }
            | Action::AssistantBubble { .. } => return crate::assistant::chat::run(self, action),
            Action::NoticesOpen
            | Action::NoticesClose
            | Action::NoticesClear
            | Action::ReportProblem
            | Action::LastStartOpen => return crate::shell::run(self, action),
            Action::HideFile { .. } | Action::UnhideFile { .. } | Action::UnhideAll { .. } => {
                return crate::hidden::run(self, action);
            }
            Action::CopyRemoveAsk { .. }
            | Action::CopyRemoveConfirm
            | Action::CopyRemoveCancel
            | Action::RecycleAsk { .. }
            | Action::RecycleConfirm { .. }
            | Action::RecycleCancel
            | Action::AskFirst { .. } => {
                return crate::copy_removal::run(self, action);
            }
            Action::CopyUse { .. } => return crate::copies::run(self, action),
            Action::Unsubscribe { .. } | Action::UnsubscribeConfirm | Action::UnsubscribeCancel => {
                return crate::unsubscribe::run(self, action);
            }
            Action::ConfirmDontAsk { .. }
            | Action::ConfirmYes
            | Action::ConfirmNo
            | Action::AskBefore { .. } => return crate::confirm::run(self, action),
            Action::WorkshopBookmark
            | Action::WorkshopRecall { .. }
            | Action::WorkshopForget { .. }
            | Action::WorkshopQuery { .. }
            | Action::WorkshopSearch { .. }
            | Action::WorkshopSort { .. }
            | Action::WorkshopTag { .. }
            | Action::WorkshopDlc { .. }
            | Action::WorkshopClear { .. }
            | Action::WorkshopSwitch { .. }
            | Action::WorkshopMore
            | Action::WorkshopDescription { .. }
            | Action::WorkshopSelect { .. }
            | Action::WorkshopRelated { .. }
            | Action::WorkshopBack
            | Action::WorkshopAdd { .. }
            | Action::WorkshopSaveList { .. }
            | Action::WorkshopWatch { .. }
            | Action::WorkshopOpenPage { .. }
            | Action::WorkshopFilters { .. }
            | Action::WorkshopDatabaseDownload
            | Action::WorkshopKeyKeep { .. }
            | Action::WorkshopKeyForget => return crate::workshop::run(self, action),
            Action::ModTextureConflicts { name } => {
                let uid = self.named(name)?;
                let text = self.mods.get(uid).unwrap().name.clone();
                self.show(Screen::Textures);
                crate::textures::run(
                    self,
                    &Action::TexturesPart {
                        part: crate::textures::Part::Conflicts,
                    },
                )?;
                return crate::textures::run(self, &Action::TexturesFilter { text });
            }
            Action::TexturesRead
            | Action::TexturesStop
            | Action::TexturesPart { .. }
            | Action::TexturesFilter { .. }
            | Action::TexturesPair { .. }
            | Action::TexturesSelect { .. }
            | Action::TexturesReplacePick { .. }
            | Action::TexturesReplaceFold { .. }
            | Action::TexturesBoost { .. }
            | Action::TexturesStep { .. }
            | Action::TexturesLook { .. }
            | Action::TexturesSplit { .. }
            | Action::TexturesZoom { .. }
            | Action::TexturesPan { .. }
            | Action::TexturesResetView
            | Action::TexturesKeep { .. }
            | Action::TexturesAllMods { .. }
            | Action::TexturesPick { .. }
            | Action::TexturesConvert { .. }
            | Action::TexturesRebuild
            | Action::TexturesRemove { .. }
            | Action::TexturesSkip { .. }
            | Action::TexturesAudit
            | Action::TexturesFindSpare
            | Action::TexturesCloseFound
            | Action::TexturesFold { .. }
            | Action::TexturesAsk { .. }
            | Action::TexturesConfirm
            | Action::TexturesCancelAsk => return crate::textures::run(self, action),
            Action::GalleryOpen { .. }
            | Action::GalleryStep { .. }
            | Action::GalleryGo { .. }
            | Action::GalleryWorkshop
            | Action::GalleryClose => return crate::gallery::run(self, action),
        })
    }

    fn save(&mut self) -> Result<String, String> {
        if self.copy_removal.busy() {
            return Err(tr("Wait for the local copy to finish moving to the Recycle Bin.").into());
        }
        let game = self.game.as_ref().ok_or(tr(
            "These are made-up mods: start with --installed to save yours",
        ))?;
        if self.saving.is_some() {
            return Err(tr("Already saving").into());
        }
        if self.live.outside.is_some() || self.live.unavailable {
            return Err(tr("Resolve the outside change to ModsConfig.xml before saving.").into());
        }
        if self.mods.changes() == 0 {
            return Ok(tr("Nothing to save").into());
        }
        let job = game.saving(self.mods.active_ids());
        let uids = self.mods.list(Side::Active).to_vec();
        let before = game.saved_ids.clone();
        let save = move || {
            job.run().map(|ids| SavedOrder {
                ids,
                before,
                uids,
                at: std::time::Instant::now(),
            })
        };
        match &self.waker {
            // A window: the disk is touched off its thread, and `poll` lands the answer.
            Some(waker) => {
                let (tx, rx) = channel();
                let waker = waker.clone();
                let locale = crate::language::current_locale();
                std::thread::spawn(move || {
                    crate::language::install(Some(locale));
                    let _ = tx.send(save());
                    waker();
                });
                self.saving = Some(rx);
                Ok(tr("Saving…").into())
            }
            None => Ok(self.saved(save()?)),
        }
    }

    fn saved(&mut self, saved: SavedOrder) -> String {
        // What was saved before stays within reach: kept, and the save noted with a way back.
        if !saved.before.is_empty() && saved.before != saved.ids {
            let undo = crate::lists::order_undo(&saved.before);
            self.history
                .remember(crate::history::Why::Save, saved.before);
            self.history.note(
                crate::lists::ORDER,
                "save",
                tr("Saved the load order to ModsConfig.xml").into(),
                undo,
            );
        }
        self.mods.mark_saved(saved.uids);
        self.live.saved_at = Some(saved.at);
        if let Some(game) = &mut self.game {
            game.saved_ids = saved.ids;
            let backup = crate::game::backup_of(&game.config);
            crate::columns::learn(self);
            return tr!(
                "Saved ModsConfig.xml (the previous one is kept as {})",
                backup.file_name().unwrap_or_default().to_string_lossy()
            );
        }
        tr("Saved").into()
    }

    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    fn plan_sort(&self, rules: &[rimstack_core::mods::infer::Inferred]) -> sorting::Preview {
        let fallback = Library::default();
        let library = self.game.as_ref().map_or(&fallback, |g| &g.library);
        let extra = sorting::Extra {
            yours: &self.yours.rules,
            community: self.community.for_sort(&self.settings.prefs.databases_off),
            hints: self.settings.prefs.patch_hints,
        };
        sorting::preview(&self.mods, library, extra, rules)
    }

    fn keep_sort(&mut self, preview: sorting::Preview) -> String {
        if self.layout.contains(&Panel::Sort) {
            self.layout.remove(&Panel::Sort);
        }
        let n = preview.moves.len();
        if n == 0 {
            return tr("Already sorted: nothing would move").into();
        }
        self.mods
            .set_active_order(preview.order, &preview.categories);
        self.dep_prompt = None;
        tr_n!(
            n,
            "Sorted: {} mod moved (undo takes it back)",
            "Sorted: {} mods moved (undo takes it back)"
        )
    }

    fn show_sort(&mut self, preview: sorting::Preview) -> String {
        let n = preview.moves.len();
        if n == 0 {
            self.sort = None;
            return tr("Already sorted: nothing would move").into();
        }
        self.sort = Some(preview);
        // The inspector shows the preview in place, so the load order keeps its width.
        // Without one on this layout, the preview docks beside the load order.
        if !self.layout.contains(&Panel::Details) && !self.layout.contains(&Panel::Sort) {
            if self.layout.contains(&Panel::Active) {
                self.layout
                    .dock_at_leaf(Panel::Sort, &Panel::Active, DockEdge::Right, 0.42);
            } else {
                self.layout.dock_at_root(Panel::Sort, DockEdge::Right, 0.35);
            }
        }
        tr_n!(
            n,
            "Sort would move {} mod: keep it or cancel",
            "Sort would move {} mods: keep it or cancel"
        )
    }

    fn check_sort_files(&mut self, scan: sorting::Scan, requested: bool) -> Result<(), String> {
        let path = self
            .history
            .path
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(|dir| dir.join("sort-file-rules-v1.json"));
        self.sort_files
            .start(scan, path, self.waker.clone(), requested)
    }

    fn poll_sort(&mut self) -> bool {
        let game = self.game.as_ref();
        let current = || game.and_then(|g| sorting::Scan::of(&self.mods, g));
        use sorting::ScanResult;
        let result = self.sort_files.poll(current, self.mods.list(Side::Active));
        match &result {
            Some(ScanResult::Current { before, after }) => {
                if before != after && self.plan_sort(before).order != self.plan_sort(after).order {
                    self.sort_files.offer = true;
                }
            }
            Some(ScanResult::Failed) => {
                self.notice = tr("Could not check mod files. Sort again to retry.").into();
            }
            _ => {}
        }
        if let Some(game) = game
            && self.waker.is_some()
        {
            let stamp = (self.mods.revision(), game.mod_stamp);
            if self.sort_checked != Some(stamp) || matches!(result, Some(ScanResult::Superseded)) {
                self.sort_checked = Some(stamp);
                if let Some(scan) = current() {
                    let _ = self.check_sort_files(scan, false);
                }
            }
        }
        result.is_some()
    }

    /// Lands finished background work and reports whether the screen changed.
    pub fn poll(&mut self) -> bool {
        let changed = self.poll_jobs();
        crate::shell::record_new(self);
        changed | crate::shell::poll(self)
    }

    fn poll_jobs(&mut self) -> bool {
        crate::language::install(self.settings.prefs.language.as_deref());
        let shared = crate::rentry::poll(self)
            | crate::steamcmd::poll(self)
            | crate::swipe::poll(self)
            | crate::assistant::chat::poll(self)
            | crate::assistant::chat::review::tick(self)
            | crate::assistant::patch::poll(self);
        let (lists, said) = self.lists.poll(self.waker.as_ref());
        if let Some(said) = said {
            self.notice = said;
        }
        let (history, said) = self.history.poll();
        if let Some(said) = said {
            self.notice = said;
        }
        let lists = lists | history | shared | crate::hub::poll(self);
        let changed = crate::downloads::poll(self) | lists | self.poll_logs();
        let changed = changed | crate::update_actions::poll(self);
        let changed = changed | self.poll_saves() | crate::live::poll(self);
        let changed = changed | crate::stats::poll(self);
        let changed = changed | crate::mod_updates::poll(self);
        let changed = changed | self.poll_sort() | crate::facts::poll(self);
        let changed = changed | crate::columns::poll(self);
        let changed = changed
            | crate::versions::poll(self)
            | crate::local_copy::poll(self)
            | crate::play::poll_backup(self);
        let changed = changed | crate::find::poll(self);
        let changed = changed | crate::textures::poll(self);
        let changed = changed | crate::community::poll(self);
        let changed = changed | crate::rimsort_tags::poll(self);
        let changed = changed | crate::reports::poll(self);
        let changed = changed | crate::hunt::poll(self);
        let changed = changed | crate::hidden::poll(self);
        let changed = changed | crate::copy_removal::poll(self);
        let changed = changed
            | match self.notes.poll() {
                Some(said) => {
                    self.notice = said;
                    true
                }
                None => false,
            };
        let changed = changed | crate::mod_menu::poll(self);
        let changed = changed | crate::settings_screen::poll(self);
        let changed = changed | crate::mod_settings::poll(self);
        let changed = changed | crate::timelapse::poll(self);
        let changed = changed | crate::modpack::flow::poll(self);
        let changed = changed | crate::workshop::poll(self);
        let changed = changed | crate::gallery::poll(self);
        let Some(rx) = &self.saving else {
            return changed;
        };
        let Ok(result) = rx.try_recv() else {
            return changed;
        };
        self.saving = None;
        let written = result.is_ok();
        self.notice = match result {
            Ok(ids) => self.saved(ids),
            Err(why) => tr!("Not saved: {}", why),
        };
        // "Save and play" starts the game once what it saved is on disk.
        crate::before_play::saved(self, written);
        true
    }

    fn poll_saves(&mut self) -> bool {
        match self.saves.poll() {
            Some(said) => {
                self.notice = said;
                true
            }
            None => false,
        }
    }

    fn poll_logs(&mut self) -> bool {
        match self.logs.poll(self.waker.as_ref()) {
            Some(said) => {
                self.notice = said;
                true
            }
            None => false,
        }
    }

    /// Shows a launch from the Logs screen's launches column: reads its log (the game's, a kept
    /// copy, or a made-up one for made-up mods), or shows what was recorded of it.
    pub(crate) fn pick_log(&mut self, pick: crate::launches::Pick) -> Result<String, String> {
        use crate::launches::{Opens, Pick};
        use crate::logs::Source;
        if self.logs.is_reading() {
            return Err(tr("Already reading a log").into());
        }
        let made_up = |s: &Self, lines: usize| Source::Sample {
            lines,
            active: crate::logs::ids_now(s),
            mods: s
                .mods
                .list(Side::Active)
                .iter()
                .filter_map(|&u| s.mods.get(u))
                .map(|m| m.name.clone())
                .take(24)
                .collect(),
        };
        let source = match (pick, &self.game) {
            (Pick::Last | Pick::Previous, Some(game)) => Source::Game {
                settings: game.settings_dir(),
                previous: pick == Pick::Previous,
                store: self.logs.store.clone(),
                kept: self.settings.prefs.logs_kept,
                active: self.mods.active_ids(),
            },
            (Pick::Last, None) => {
                let lines = match self.logs.sample_lines {
                    0 => 200_000,
                    n => n,
                };
                made_up(self, lines)
            }
            (Pick::Previous, None) => made_up(self, 30_000),
            (Pick::Recorded(at), _) => {
                let launch = self.logs.history.recorded.get(at).ok_or_else(|| {
                    tr!(
                        "There are {} recorded launches; {} isn't one",
                        self.logs.history.recorded.len(),
                        at
                    )
                })?;
                match launch.opens.clone() {
                    Opens::Kept(path) => {
                        Source::File(crate::launches::kept_log(self.logs.store.as_ref(), &path)?)
                    }
                    Opens::Sample(lines) if self.game.is_none() => made_up(self, lines),
                    Opens::Sample(_) | Opens::Nothing => {
                        let said = self.logs.show_record(at)?;
                        self.show(Screen::Logs);
                        return Ok(said);
                    }
                }
            }
        };
        self.open_log(source, Some(pick))
    }

    /// Every mod, the load order's with their code: an error can name an inactive mod by its
    /// package ID, but only a loaded mod's code can be in a trace.
    pub(crate) fn log_owners(&self) -> crate::logs::Owners {
        Side::ALL
            .into_iter()
            .flat_map(|side| self.mods.list(side).iter().map(move |&u| (side, u)))
            .filter_map(|(side, u)| {
                let m = self.mods.get(u)?;
                let active = side == Side::Active;
                Some(match &self.game {
                    Some(game) => {
                        let installed = game.library.get(m.installed?)?.clone();
                        crate::logs::Owner::installed(installed, m.name.clone(), active)
                    }
                    None => crate::logs::Owner::made_up(m.name.clone()),
                })
            })
            .collect()
    }

    /// Reads a log for the Logs panel and opens the panel if it's closed. `pick` is the launch
    /// it's shown as in the launches column; `None` for a log opened by its path.
    pub(crate) fn open_log(
        &mut self,
        source: crate::logs::Source,
        pick: Option<crate::launches::Pick>,
    ) -> Result<String, String> {
        if self.logs.is_reading() {
            return Err(tr("Already reading a log").into());
        }
        self.logs.reading_pick = pick;
        let owners = self.log_owners();
        let said = self.logs.open(source, owners, self.waker.as_ref())?;
        self.show(Screen::Logs);
        if !self.layout.contains(&Panel::Logs) {
            self.layout.dock_at_root(Panel::Logs, DockEdge::Bottom, 0.5);
            self.layout_changed();
        }
        Ok(said)
    }

    /// Applies a resolved dock drop: from a drag, the tray, or an action.
    pub fn drop_panel(
        &mut self,
        panel: Panel,
        target: &DockDropTarget<Panel>,
    ) -> Result<String, String> {
        let outcome = self.layout.apply_drop(panel, target, 0.5);
        if !outcome.changed() {
            return Err(tr!("{} stays where it is", tr(panel.title())));
        }
        self.layout_changed();
        Ok(match outcome {
            rune_kit::shell::DockOutcome::Replaced { previous } => {
                tr!(
                    "{} took {}'s place; {} waits in the tray",
                    tr(panel.title()),
                    tr(previous.title()),
                    tr(previous.title())
                )
            }
            rune_kit::shell::DockOutcome::Swapped => tr!("Swapped {}", tr(panel.title())),
            _ => tr!("Docked {}", tr(panel.title())),
        })
    }

    pub fn set_layout(&mut self, layout: DockLayout<Panel>) {
        self.layout = layout;
        self.layout_changed();
    }

    pub fn layout_changed(&mut self) {
        if let Some(path) = &self.layout_path {
            let saved = layout::Workspace {
                hub: Some(self.hub.view.filters()),
                ..self.workspace()
            };
            layout::save_in_background(path.clone(), &saved);
        }
    }

    /// Every tab's layout, the showing one included.
    pub fn workspace(&self) -> layout::Workspace {
        let mut screens = self.stashed.clone();
        screens.insert(self.screen, self.layout.clone());
        // The survey belongs to a game just played: never kept for the next start.
        for kept in screens.values_mut() {
            kept.remove(&Panel::Survey);
        }
        layout::Workspace {
            screen: self.screen,
            screens,
            hub: None,
        }
    }

    /// Starts from a kept workspace: its tab showing, the rest stashed.
    pub fn restore_workspace(&mut self, mut w: layout::Workspace) {
        for kept in w.screens.values_mut() {
            kept.remove(&Panel::Survey);
        }
        self.screen_history.clear();
        self.screen = w.screen;
        self.layout = w
            .screens
            .remove(&w.screen)
            .unwrap_or_else(|| w.screen.default_layout());
        self.stashed = w.screens;
    }

    /// Shows `screen`'s tab, keeping the one showing for when it comes back.
    pub fn show(&mut self, screen: Screen) {
        if screen == self.screen {
            return;
        }
        let next = self
            .stashed
            .remove(&screen)
            .unwrap_or_else(|| screen.default_layout());
        // Leaving a screen keeps what was arranged on it.
        self.customizing = None;
        let was = std::mem::replace(&mut self.layout, next);
        self.stashed.insert(self.screen, was);
        if self.screen_history.len() == 32 {
            self.screen_history.remove(0);
        }
        self.screen_history.push(self.screen);
        self.screen = screen;
        if screen == Screen::Hub {
            crate::saves::wanted(self);
            crate::workshop::wanted(self);
        }
        self.layout_changed();
    }

    /// Moves the selection within its list's shown rows.
    pub fn step_selection(&mut self, by: isize) {
        let Some(uid) = self.selected else { return };
        let Some((side, _)) = self.mods.place(uid) else {
            return;
        };
        let shown: Vec<u32> = self
            .mods
            .rows(side)
            .iter()
            .filter_map(|r| if let Row::Mod(u) = r { Some(*u) } else { None })
            .collect();
        if let Some(at) = shown.iter().position(|&u| u == uid) {
            let to = (at as isize + by).clamp(0, shown.len() as isize - 1) as usize;
            self.selected = Some(shown[to]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 30 active and 50 inactive mods, every name distinct.
    fn app() -> App {
        let (mut active, mut inactive) = (Vec::new(), Vec::new());
        for (i, m) in demo::generate(80).into_iter().enumerate() {
            if i % 8 < 3 {
                active.push(m)
            } else {
                inactive.push(m)
            }
        }
        App::with(Mods::new(active, inactive), "test")
    }

    fn first_name(a: &App, side: Side) -> String {
        a.mods.get(a.mods.list(side)[0]).unwrap().name.clone()
    }

    #[test]
    fn actions_from_json_drive_the_app_by_name() {
        let mut a = app();
        let name = first_name(&a, Side::Inactive);
        let script = format!(
            r#"[{{"do":"activate","name":"{name}"}},{{"do":"close","panel":"details"}},
               {{"do":"dock","panel":"details","target":"inactive","edge":"Bottom"}}]"#
        );
        let actions: Vec<Action> = serde_json::from_str(&script).unwrap();
        for action in &actions {
            a.apply(action).unwrap();
        }
        assert_eq!(
            a.mods.place(a.find(&name).unwrap()).unwrap().0,
            Side::Active
        );
        assert!(a.layout.contains(&Panel::Details));
        assert_eq!(
            layout::closed(&a.layout),
            vec![Panel::Swipe, Panel::Overview, Panel::Assistant]
        );
        assert!(
            a.apply(&Action::Select {
                name: "Not a mod".into()
            })
            .is_err()
        );
    }

    #[test]
    fn dropping_a_closed_panel_on_a_centre_replaces_and_trays_the_other() {
        let mut a = app();
        let drop = DockDropTarget::Leaf {
            pane: Panel::Details,
            edge: DockEdge::Center,
        };
        a.drop_panel(Panel::Swipe, &drop).unwrap();
        assert!(a.layout.contains(&Panel::Swipe));
        assert_eq!(
            layout::closed(&a.layout),
            vec![Panel::Details, Panel::Overview, Panel::Assistant]
        );
    }

    #[test]
    fn presets_and_customize_round_trip_layouts() {
        let mut a = app();
        a.apply(&Action::Preset {
            preset: Preset::Mirrored,
        })
        .unwrap();
        let mirrored = a.layout.clone();
        a.apply(&Action::Customize).unwrap();
        assert!(a.is_customizing());
        a.apply(&Action::Close {
            panel: Panel::Details,
        })
        .unwrap();
        assert!(!a.layout.contains(&Panel::Details));
        a.apply(&Action::CustomizeCancel).unwrap();
        assert_eq!(a.layout, mirrored, "Cancel puts the layout back");
        assert!(!a.is_customizing());

        a.apply(&Action::Preset {
            preset: Preset::Focus,
        })
        .unwrap();
        assert_eq!(a.layout, Preset::Focus.layout());
        a.apply(&Action::Customize).unwrap();
        a.apply(&Action::Open {
            panel: Panel::Overview,
        })
        .unwrap();
        a.apply(&Action::CustomizeDone).unwrap();
        assert!(a.layout.contains(&Panel::Overview), "Done keeps changes");
    }

    /// A load order of `n` made-up mods with package IDs, and a `ModsConfig.xml` in a folder of
    /// its own that holds it.
    fn saveable(n: usize) -> (App, std::path::PathBuf) {
        let mut active = demo::generate(n);
        for (i, m) in active.iter_mut().enumerate() {
            m.id = format!("test.mod{i}");
        }
        let inactive: Vec<_> = demo::generate(5)
            .into_iter()
            .enumerate()
            .map(|(i, mut m)| {
                m.id = format!("test.spare{i}");
                m.name = format!("Spare {i}");
                m
            })
            .collect();
        let dir = std::env::temp_dir().join(format!("rimhub-save-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("ModsConfig.xml");
        let lis: String = active
            .iter()
            .map(|m| {
                format!(
                    "
    <li>{}</li>",
                    m.id
                )
            })
            .collect();
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>
<ModsConfigData>
  <version>1.6</version>
  <activeMods>{lis}
  </activeMods>
</ModsConfigData>
"
        );
        std::fs::write(&config, xml).unwrap();
        let mut library = Library::default();
        library.active = active.clone();
        let mut app = App::with(Mods::new(active, inactive), "test");
        app.game = Some(Game::at(config.clone(), library));
        (app, config)
    }

    #[test]
    fn save_writes_modsconfig_keeps_a_backup_and_refuses_outside_changes() {
        let (mut a, config) = saveable(6);
        assert_eq!(a.apply(&Action::Save), Ok(()));
        assert_eq!(a.notice, "Nothing to save");
        a.apply(&Action::Activate {
            name: "Spare 0".into(),
        })
        .unwrap();
        a.apply(&Action::Save).unwrap();
        let written = rimstack_core::rimworld::modsconfig::read(&config)
            .unwrap()
            .active;
        assert!(written.contains(&"test.spare0".to_string()));
        assert!(
            crate::game::backup_of(&config).exists(),
            "the old file is kept beside it"
        );
        assert_eq!(a.mods.changes(), 0);

        // Someone else rewrites the file: the next save refuses rather than overwrite it.
        let text = std::fs::read_to_string(&config)
            .unwrap()
            .replace("test.mod1", "other.mod");
        std::fs::write(&config, text).unwrap();
        a.apply(&Action::Deactivate {
            name: "Spare 0".into(),
        })
        .unwrap();
        let refused = a.apply(&Action::Save).unwrap_err();
        assert!(refused.contains("changed outside"), "{refused}");
        let _ = std::fs::remove_dir_all(config.parent().unwrap());
    }

    #[test]
    fn saving_keeps_the_order_it_replaced_and_taking_it_back_puts_that_on_show() {
        use crate::history::{Why, order_ids};
        let (mut a, _config) = saveable(7);
        let before = order_ids(&a);
        a.apply(&Action::Activate {
            name: "Spare 0".into(),
        })
        .unwrap();
        let saved = order_ids(&a);
        a.apply(&Action::Save).unwrap();
        let kept = &a.history.kept;
        assert_eq!(kept.earlier.len(), 1);
        assert_eq!(
            (kept.earlier[0].why, &kept.earlier[0].ids),
            (Why::Save, &before)
        );
        assert_eq!(kept.journal.len(), 1);
        let save = kept.journal[0].clone();
        assert_eq!(save.kind, crate::lists::ORDER);
        assert_eq!(save.undo["ids"], serde_json::json!(before));

        a.apply(&Action::HistoryTakeBack { id: save.id }).unwrap();
        assert_eq!(
            order_ids(&a),
            before,
            "the order before the save is on show"
        );
        assert!(a.history.entry(save.id).unwrap().taken_back);
        assert!(a.mods.changes() > 0, "nothing is written until Save");
        let err = a
            .apply(&Action::HistoryTakeBack { id: save.id })
            .unwrap_err();
        assert!(err.contains("already"), "{err}");
        // What was on show is kept too, and restoring it is one undo step.
        let other = a.history.kept.earlier.last().unwrap().clone();
        assert_eq!((other.why, &other.ids), (Why::List, &saved));
        a.apply(&Action::EarlierRestore { id: other.id }).unwrap();
        assert_eq!(order_ids(&a), saved);
        a.apply(&Action::Undo).unwrap();
        assert_eq!(order_ids(&a), before);
        assert!(a.apply(&Action::EarlierRestore { id: 99 }).is_err());
        assert!(a.apply(&Action::HistoryTakeBack { id: 99 }).is_err());
    }

    #[test]
    fn a_sort_and_a_hunt_keep_the_order_before_them_and_a_sort_is_taken_back() {
        use crate::history::{Why, order_ids};
        let mut a = app();
        let order = a.mods.list(Side::Active).to_vec();
        let last = a.mods.get(*order.last().unwrap()).unwrap().name.clone();
        let first = a.mods.get(order[0]).unwrap().name.clone();
        a.apply(&Action::MoveBefore {
            name: last,
            before: first,
        })
        .unwrap();
        let unsorted = order_ids(&a);
        a.apply(&Action::Sort).unwrap();
        assert_ne!(order_ids(&a), unsorted);
        let earlier = a.history.kept.earlier.last().unwrap().clone();
        assert_eq!((earlier.why, &earlier.ids), (Why::Sort, &unsorted));
        let sort = a.history.kept.journal.last().unwrap().clone();
        assert_eq!(sort.what, "Sorted the load order");
        a.apply(&Action::HistoryTakeBack { id: sort.id }).unwrap();
        assert_eq!(order_ids(&a), unsorted);

        a.apply(&Action::EarlierRestore { id: earlier.id }).unwrap();
        assert_eq!(a.notice, "That is the load order already");
        let mut a = App::demo();
        let before = order_ids(&a);
        a.apply(&Action::HuntStart).unwrap();
        let hunt = a.history.kept.earlier.last().unwrap();
        assert_eq!((hunt.why, &hunt.ids), (Why::Hunt, &before));
    }

    #[test]
    fn made_up_mods_refuse_to_save() {
        let mut a = app();
        let name = first_name(&a, Side::Inactive);
        a.apply(&Action::Activate { name }).unwrap();
        assert!(a.apply(&Action::Save).unwrap_err().contains("made-up"));
    }

    #[test]
    fn sort_previews_every_move_then_keeps_it_as_one_undo_step() {
        let mut a = app();
        let order = a.mods.list(Side::Active).to_vec();
        let last = a.mods.get(*order.last().unwrap()).unwrap().name.clone();
        let first = a.mods.get(order[0]).unwrap().name.clone();
        // An interface mod dragged to the top: the categories say it belongs back down.
        a.apply(&Action::MoveBefore {
            name: last.clone(),
            before: first,
        })
        .unwrap();
        let moved = a.mods.list(Side::Active).to_vec();
        a.apply(&Action::SortPreview).unwrap();
        let preview = a.sort.clone().expect("a sort on show");
        assert!(
            preview.moves.iter().any(|m| m.name == last),
            "{:?}",
            preview.moves
        );
        assert!(preview.moves.iter().all(|m| !m.why.is_empty()));
        assert_eq!(
            a.mods.list(Side::Active),
            moved.as_slice(),
            "nothing moves before Keep"
        );
        assert_eq!(a.view(), crate::workbench::View::Sort);

        a.apply(&Action::SortApply).unwrap();
        let cats: Vec<_> = a
            .mods
            .list(Side::Active)
            .iter()
            .map(|&u| a.mods.get(u).unwrap().category)
            .collect();
        assert!(
            cats.windows(2).all(|w| w[0] <= w[1]),
            "back among its category: {cats:?}"
        );
        assert_ne!(
            a.mods.list(Side::Active)[0],
            moved[0],
            "the dragged mod left the top"
        );
        assert_eq!(a.view(), crate::workbench::View::Details);
        a.apply(&Action::Sort).unwrap();
        assert!(a.sort.is_none(), "sorting the result again moves nothing");
        a.apply(&Action::Undo).unwrap();
        assert_eq!(a.mods.list(Side::Active), moved.as_slice());
    }

    #[test]
    fn revert_goes_back_to_the_saved_order() {
        let mut a = app();
        let before = a.mods.list(Side::Active).to_vec();
        let name = first_name(&a, Side::Inactive);
        a.apply(&Action::Activate { name }).unwrap();
        a.apply(&Action::Revert).unwrap();
        assert_eq!(a.mods.list(Side::Active), before.as_slice());
        assert_eq!(a.mods.changes(), 0);
    }

    #[test]
    fn each_tab_keeps_its_own_layout_and_presets_go_back_to_mods() {
        let mut a = app();
        a.apply(&Action::Close {
            panel: Panel::Details,
        })
        .unwrap();
        a.apply(&Action::Screen {
            screen: Screen::Downloads,
        })
        .unwrap();
        assert!(a.layout.contains(&Panel::Downloads));
        // Side by side: a Mods panel opened on the Downloads tab stays there.
        a.apply(&Action::Open {
            panel: Panel::Active,
        })
        .unwrap();
        a.apply(&Action::Screen {
            screen: Screen::Mods,
        })
        .unwrap();
        assert!(
            !a.layout.contains(&Panel::Details),
            "Mods came back as it was left"
        );
        a.apply(&Action::Screen {
            screen: Screen::Downloads,
        })
        .unwrap();
        assert!(a.layout.contains(&Panel::Active));
        a.apply(&Action::Preset {
            preset: Preset::Focus,
        })
        .unwrap();
        assert_eq!(a.screen, Screen::Mods);
        assert_eq!(a.layout, Preset::Focus.layout());
        let w = a.workspace();
        assert_eq!(w.screens.len(), 2, "Mods and Downloads were visited");
        let mut b = app();
        b.restore_workspace(w.clone());
        assert_eq!(b.workspace(), w);
    }

    #[test]
    fn swipe_walks_the_shown_inactive_mods() {
        let mut a = app();
        let first = a.swipe_next().unwrap();
        a.apply(&Action::SwipeSkip).unwrap();
        let second = a.swipe_next().unwrap();
        assert_ne!(first, second);
        a.apply(&Action::SwipeAdd).unwrap();
        assert_eq!(a.mods.place(second).unwrap().0, Side::Active);
        a.apply(&Action::SwipeRestart).unwrap();
        assert_eq!(a.swipe_next(), Some(first));
    }

    #[test]
    fn language_action_validates_and_persists_locale() {
        let mut a = App::demo();
        a.apply(&Action::LanguageSet {
            locale: "fr".into(),
        })
        .unwrap();
        assert_eq!(a.settings.prefs.language.as_deref(), Some("fr"));
        assert!(
            a.apply(&Action::LanguageSet {
                locale: "xx".into()
            })
            .is_err()
        );
        let serialized = serde_json::to_string(&a.settings.prefs).unwrap();
        assert_eq!(
            crate::prefs::parse(&serialized).0.language.as_deref(),
            Some("fr")
        );
        assert_eq!(crate::prefs::parse("{}").0.language, None);
    }

    #[test]
    fn action_messages_are_worded_in_the_chosen_language() {
        let mut a = App::demo();
        a.settings.prefs.language = Some("de".into());
        let why = a.apply(&Action::Undo).unwrap_err();
        assert_eq!(why, "Nichts zum Rückgängigmachen");
        a.apply(&Action::SwipeRestart).unwrap();
        assert_eq!(a.notice, "Mod Swipe beginnt von vorn");
        a.settings.prefs.language = None;
        assert_eq!(a.apply(&Action::Undo).unwrap_err(), "Nothing to undo");
    }

    #[test]
    fn settings_open_as_a_tab_and_themes_apply_by_key() {
        use crate::theme::ThemeName;
        let mut a = app();
        a.apply(&Action::SettingsOpen).unwrap();
        assert_eq!(a.screen, Screen::Settings);
        assert!(a.layout.contains(&Panel::Settings));
        assert!(layout::closed_on(&a.layout, Screen::Settings).is_empty());
        let json = r#"[{"do":"theme_set","theme":"contrast"},{"do":"text_size","scale":1.1}]"#;
        let actions: Vec<Action> = serde_json::from_str(json).unwrap();
        for action in &actions {
            a.apply(action).unwrap();
        }
        assert_eq!(a.settings.theme().name, ThemeName::Contrast);
        assert_eq!(a.settings.prefs.text_scale, 1.1);
        assert!(a.apply(&Action::TextSize { scale: 3.0 }).is_err());
        assert!(
            a.apply(&Action::ThemeSet {
                theme: ThemeName::Own
            })
            .is_err(),
            "no theme.json in a test"
        );
        a.apply(&Action::SettingsClose).unwrap();
        assert_eq!(a.screen, Screen::Mods);
        assert!(!a.layout.contains(&Panel::Settings));
        assert!(a.apply(&Action::SettingsClose).is_err());
    }

    #[test]
    fn log_actions_open_filter_and_jump_and_refuse_in_words() {
        let mut a = app();
        let err = a.apply(&Action::LogsOpen { path: None }).unwrap_err();
        assert!(err.contains("made-up mods"), "{err}");
        assert!(a.apply(&Action::LogsFilter { text: "x".into() }).is_ok());
        assert!(a.apply(&Action::LogsSelectGroup { at: 0 }).is_err());

        a.apply(&Action::LogsGenerate { lines: 5_000 }).unwrap();
        assert!(
            a.layout.contains(&Panel::Logs),
            "opening a log opens its panel"
        );
        assert!(a.notice.starts_with("Read 5"), "{}", a.notice);
        let groups = a.logs.loaded.as_ref().unwrap().groups.clone();
        assert!(
            groups.iter().any(|g| !g.mods.is_empty()),
            "traces point at the mods shown"
        );

        a.apply(&Action::LogsFilter {
            text: "WARN".into(),
        })
        .unwrap();
        let shown = a.logs.rows();
        assert!(shown > 0 && shown < 5_000, "{shown}");
        a.apply(&Action::LogsSelectGroup { at: 0 }).unwrap();
        assert_eq!(a.logs.rows(), shown);
        a.apply(&Action::LogsSource).unwrap();
        assert_eq!(a.logs.line, Some(groups[0].line));
        a.apply(&Action::LogsPage {
            page: crate::logs::Page::Errors,
        })
        .unwrap();
        assert_eq!(a.logs.rows(), shown);
        assert!(
            a.apply(&Action::LogsSelectLine {
                line: 0,
                how: Default::default()
            })
            .is_err()
        );
        a.apply(&Action::LogsSelectLine {
            line: 3,
            how: Default::default(),
        })
        .unwrap();
        assert_eq!(a.logs.line, Some(2));
    }

    #[test]
    fn made_up_launches_open_their_logs_note_their_errors_and_show_a_record_without_one() {
        use crate::launches::Pick;
        let mut a = app();
        a.apply(&Action::LogsGenerate { lines: 4_000 }).unwrap();
        let distinct = a.logs.loaded.as_ref().unwrap().distinct();
        assert_eq!(a.logs.picked, Some(Pick::Last));
        assert_eq!(a.logs.history.errors(Pick::Last), Some(distinct));
        assert_eq!(a.logs.history.errors(Pick::Previous), None, "not read yet");
        assert!(a.logs.history.outside);

        a.apply(&Action::LogsPick {
            log: Pick::Previous,
        })
        .unwrap();
        assert_eq!(a.logs.picked, Some(Pick::Previous));
        let previous = a.logs.loaded.as_ref().unwrap().distinct();
        assert_eq!(a.logs.history.errors(Pick::Previous), Some(previous));
        assert_eq!(
            a.logs.history.errors(Pick::Last),
            Some(distinct),
            "kept as read"
        );

        // A recorded launch without a kept log shows what was recorded; the log stays.
        let lines = a.logs.loaded.as_ref().unwrap().lines();
        a.apply(&Action::LogsPick {
            log: Pick::Recorded(1),
        })
        .unwrap();
        assert!(a.logs.record_shown().is_some());
        assert_eq!(a.logs.loaded.as_ref().unwrap().lines(), lines);
        a.apply(&Action::LogsPick {
            log: Pick::Recorded(0),
        })
        .unwrap();
        assert_eq!(a.logs.picked, Some(Pick::Recorded(0)));
        assert!(a.logs.record_shown().is_none());
        let err = a
            .apply(&Action::LogsPick {
                log: Pick::Recorded(99),
            })
            .unwrap_err();
        assert!(err.contains("isn't one"), "{err}");

        a.apply(&Action::LogsPick { log: Pick::Last }).unwrap();
        assert_eq!(a.logs.loaded.as_ref().unwrap().lines(), 4_000);
        assert!(!a.logs.wrap_trace);
        a.apply(&Action::LogsWrapTrace { on: true }).unwrap();
        assert!(a.logs.wrap_trace);

        // An action names a launch as `--actions` writes it.
        let pick: Action =
            serde_json::from_str(r#"{"do": "logs_pick", "log": {"recorded": 2}}"#).unwrap();
        assert!(matches!(
            pick,
            Action::LogsPick {
                log: Pick::Recorded(2)
            }
        ));
    }

    #[test]
    fn incomplete_launch_recovery_keeps_the_current_order() {
        let mut a = app();
        a.apply(&Action::LogsGenerate { lines: 500 }).unwrap();
        let before = crate::logs::ids_now(&a);
        a.logs.history.recorded[3]
            .ids
            .push("missing.fixture".into());
        assert!(a.apply(&Action::LogsUseList { launch: Some(3) }).is_err());
        assert_eq!(crate::logs::ids_now(&a), before);
    }

    #[test]
    fn a_recorded_load_order_is_used_as_an_unsaved_edit_that_undo_takes_back() {
        let mut a = app();
        assert!(a.apply(&Action::LogsUseList { launch: None }).is_err());
        a.apply(&Action::LogsGenerate { lines: 500 }).unwrap();
        let before = crate::logs::ids_now(&a);
        let since = crate::logs::since(&a).unwrap();
        assert_eq!((since.added.len(), since.removed.len()), (2, 1));
        assert!(since.reordered);
        assert!(
            since.added.iter().all(|name| a.find(name).is_some()),
            "by name: {:?}",
            since.added
        );

        a.apply(&Action::LogsSinceList { on: true }).unwrap();
        assert!(a.logs.since_open);
        let error = a.apply(&Action::LogsUseList { launch: None }).unwrap_err();
        assert!(error.contains("madeup.retired0"), "{error}");
        assert_eq!(crate::logs::ids_now(&a), before);
        // A complete recorded order can still be staged and undone.
        a.apply(&Action::LogsUseList { launch: Some(3) }).unwrap();
        assert!(a.notice.contains("Save writes it"));
        assert_eq!(a.screen, crate::layout::Screen::Mods);
        assert_ne!(crate::logs::ids_now(&a), before);
        assert!(a.mods.changes() > 0, "an edit, not a save");
        assert_eq!(crate::logs::ids_now(&a).len(), before.len() - 1);
        a.apply(&Action::Undo).unwrap();
        assert_eq!(crate::logs::ids_now(&a), before);
        assert!(a.apply(&Action::LogsUseList { launch: Some(99) }).is_err());
    }

    #[test]
    fn look_alike_errors_fold_and_the_groups_filter_by_text_or_mod() {
        let mut a = app();
        assert!(
            a.apply(&Action::LogsFilterErrors { text: "x".into() })
                .is_err()
        );
        a.apply(&Action::LogsGenerate { lines: 5_000 }).unwrap();
        let loaded = a.logs.loaded.clone().unwrap();
        let start = (0..loaded.groups.len())
            .find(|&at| a.logs.run(at).is_some())
            .expect("the sample holds a run of look-alikes");
        let (more, open) = a.logs.run(start).unwrap();
        assert!(more >= 2 && !open);
        let folded = a.logs.listed().len();
        assert_eq!(folded + more, loaded.groups.len());
        a.apply(&Action::LogsToggleRun { at: start }).unwrap();
        assert_eq!(a.logs.listed().len(), folded + more);
        // Folding with a hidden member selected selects the one it folds under.
        a.apply(&Action::LogsSelectGroup { at: start + 1 }).unwrap();
        a.apply(&Action::LogsToggleRun { at: start }).unwrap();
        assert_eq!(a.logs.group, Some(start));
        // Selecting a folded error opens its run.
        a.apply(&Action::LogsSelectGroup { at: start + 1 }).unwrap();
        assert!(a.logs.listed().contains(&(start + 1)));
        assert!(a.apply(&Action::LogsToggleRun { at: 9_999 }).is_err());

        a.apply(&Action::LogsFilterErrors {
            text: "MUFFALO".into(),
        })
        .unwrap();
        assert_eq!(a.logs.listed().len(), more + 1, "every one that matches");
        let name = loaded
            .groups
            .iter()
            .find_map(|g| g.mods.first().cloned())
            .unwrap();
        a.apply(&Action::LogsFilterErrors { text: name.clone() })
            .unwrap();
        assert!(!a.logs.listed().is_empty());
        let wanted = name.to_lowercase();
        assert!(a.logs.listed().iter().all(|&at| {
            let g = &loaded.groups[at];
            g.head.to_lowercase().contains(&wanted)
                || g.mods.iter().any(|m| m.to_lowercase().contains(&wanted))
        }));

        a.apply(&Action::LogsSelectMod { at: 1 }).unwrap();
        assert_eq!(a.logs.culprit, Some(1));
        assert!(a.apply(&Action::LogsSelectMod { at: 999 }).is_err());
    }

    #[test]
    fn a_log_is_read_again_its_path_and_lines_copied_and_its_file_opened() {
        let mut a = app();
        assert!(a.apply(&Action::LogsReread).is_err(), "no log yet");
        assert!(a.apply(&Action::LogsCopyLine { line: None }).is_err());
        a.apply(&Action::LogsGenerate { lines: 300 }).unwrap();
        let err = a.apply(&Action::LogsCopyPath).unwrap_err();
        assert!(err.contains("made up"), "{err}");
        assert!(a.apply(&Action::LogsOpenFile).is_err());
        a.apply(&Action::LogsReread).unwrap();
        assert_eq!(a.logs.loaded.as_ref().unwrap().lines(), 300);

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("Player.log");
        std::fs::write(&path, "one\ntwo\n").unwrap();
        a.apply(&Action::LogsOpen {
            path: Some(path.display().to_string()),
        })
        .unwrap();
        a.apply(&Action::LogsCopyPath).unwrap();
        assert_eq!(a.clipboard.take(), Some(path.display().to_string()));
        a.apply(&Action::LogsOpenFile).unwrap();
        assert_eq!(a.opening.len(), 1);
        a.apply(&Action::LogsCopyLine { line: Some(2) }).unwrap();
        assert_eq!(a.clipboard.take().as_deref(), Some("two"));
        a.apply(&Action::LogsSelectLine {
            line: 1,
            how: Default::default(),
        })
        .unwrap();
        a.apply(&Action::LogsCopyLine { line: None }).unwrap();
        assert_eq!(a.clipboard.take().as_deref(), Some("one"));
        assert!(a.apply(&Action::LogsCopyLine { line: Some(3) }).is_err());
        a.apply(&Action::LogsLineMenu { line: Some(2) }).unwrap();
        assert_eq!(a.logs.line, Some(1));
        assert_eq!(a.mod_menu.wanted, Some(crate::mod_menu::Wanted::LogLine(1)));
        // Read again picks up what the game has written since.
        std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
        a.apply(&Action::LogsReread).unwrap();
        assert_eq!(a.logs.loaded.as_ref().unwrap().lines(), 3);

        a.apply(&Action::LogsWrapLines { on: true }).unwrap();
        assert!(a.logs.wrap_lines);
    }

    #[test]
    fn log_drag_ranges_extend_and_shrink_in_both_directions() {
        let mut a = app();
        a.apply(&Action::LogsGenerate { lines: 50 }).unwrap();
        for (from, to, count) in [(3, 7, 5), (3, 5, 3), (7, 3, 5), (7, 7, 1)] {
            a.apply(&Action::LogsSelectRange { from, to }).unwrap();
            assert_eq!(a.logs.line, Some(to - 1));
            assert_eq!(a.logs.selection_count(), count);
            assert!((from.min(to)..=from.max(to)).all(|line| a.logs.is_selected(line - 1)));
            a.apply(&Action::LogsCopySelection).unwrap();
            let loaded = a.logs.loaded.as_ref().unwrap();
            let expected = (from.min(to)..=from.max(to))
                .map(|line| loaded.line(line - 1))
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(a.clipboard.take().as_deref(), Some(expected.as_str()));
        }
    }

    #[test]
    fn log_range_toggle_and_copy_use_the_visible_rows_and_full_text() {
        use crate::logs::LineSelection::{Only, Range, Toggle};

        let mut a = app();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("Player.log");
        let long = format!("keep {}", "very long text ".repeat(100));
        std::fs::write(&path, format!("keep first\nskip\n{long}\nkeep last\n")).unwrap();
        a.apply(&Action::LogsOpen {
            path: Some(path.display().to_string()),
        })
        .unwrap();
        a.apply(&Action::LogsFilter {
            text: "keep".into(),
        })
        .unwrap();

        a.apply(&Action::LogsSelectLine { line: 4, how: Only })
            .unwrap();
        a.apply(&Action::LogsSelectLine {
            line: 1,
            how: Range,
        })
        .unwrap();
        assert_eq!(a.logs.selection_count(), 3);
        assert!(!a.logs.is_selected(1), "the filtered line is skipped");
        a.apply(&Action::LogsSelectLine {
            line: 1,
            how: Toggle,
        })
        .unwrap();
        assert_eq!(a.logs.selection_count(), 2);
        a.apply(&Action::LogsCopySelection).unwrap();
        assert_eq!(a.clipboard.take(), Some(format!("{long}\nkeep last")));

        a.apply(&Action::LogsClearSelection).unwrap();
        assert_eq!(a.logs.selection_count(), 1);
        assert!(a.logs.is_selected(a.logs.line.unwrap()));
        let line = a.logs.line.unwrap() + 1;
        a.apply(&Action::LogsSelectLine { line, how: Toggle })
            .unwrap();
        assert_eq!(a.logs.selection_count(), 0);
        a.apply(&Action::LogsSelectLine { line: 4, how: Only })
            .unwrap();
        a.apply(&Action::LogsSelectLine {
            line: 1,
            how: Range,
        })
        .unwrap();
        a.apply(&Action::LogsReread).unwrap();
        assert_eq!(a.logs.selection_count(), 0);
    }

    #[test]
    fn a_game_log_notes_the_recorded_launch_keeps_both_logs_and_opens_a_kept_one() {
        use crate::launches::{Opens, Pick, Store};
        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("settings");
        std::fs::create_dir_all(settings.join("Config")).unwrap();
        std::fs::create_dir_all(settings.join("Logs")).unwrap();
        let write = |name: &str, text: &str, secs: u64| {
            let path = settings.join("Logs").join(name);
            std::fs::write(&path, text).unwrap();
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(at)
                .unwrap();
        };
        let stamp = "2026-12-07 10:00:00.000";
        write(
            "Player-prev.log",
            &format!("{stamp} INFO  [Verse] RimWorld 1.7.1 rev1\n{stamp} ERROR XML error: one\n"),
            1_000_000,
        );
        write(
            "Player.log",
            &format!(
                "{stamp} INFO  [Verse] RimWorld 1.7.2 rev2\n{stamp} ERROR XML error: one\n{stamp} ERROR Could not load\n"
            ),
            2_000_000,
        );
        let mut a = app();
        a.game = Some(Game::at(
            settings.join("Config/ModsConfig.xml"),
            Library::default(),
        ));
        let store = Store {
            dir: root.path().join(crate::brand::FOLDER),
        };
        store.record(&["ann.roads".to_string()], 1_999_990).unwrap();
        a.logs.store = Some(store.clone());

        a.apply(&Action::LogsOpen { path: None }).unwrap();
        let loaded = a.logs.loaded.clone().unwrap();
        assert_eq!(loaded.version.as_deref(), Some("1.7.2 rev2"));
        assert_eq!(loaded.distinct(), 2);
        assert_eq!(
            rimstack_core::kept::launches::read(&store.file())[0].errors,
            Some(2),
            "the launch's outcome is noted"
        );
        let history = &a.logs.history;
        assert!(!history.outside, "written just after the launch");
        assert_eq!(history.errors(Pick::Last), Some(2));
        assert_eq!(history.errors(Pick::Recorded(0)), Some(2));
        let Opens::Kept(kept) = history.recorded[0].opens.clone() else {
            panic!("the log written after the launch is kept: {history:?}");
        };
        assert!(kept.starts_with(store.logs()));

        a.apply(&Action::LogsPick {
            log: Pick::Previous,
        })
        .unwrap();
        let loaded = a.logs.loaded.clone().unwrap();
        assert_eq!(loaded.version.as_deref(), Some("1.7.1 rev1"));
        assert_eq!(a.logs.history.errors(Pick::Previous), Some(1));

        a.apply(&Action::LogsPick {
            log: Pick::Recorded(0),
        })
        .unwrap();
        let loaded = a.logs.loaded.clone().unwrap();
        assert_eq!(loaded.name, kept.display().to_string());
        assert_eq!(a.logs.picked, Some(Pick::Recorded(0)));
        // The game's folder holds only what the game wrote.
        assert_eq!(std::fs::read_dir(settings.join("Logs")).unwrap().count(), 2);
    }

    #[test]
    fn a_layout_style_moves_the_panels_and_sets_the_matching_options() {
        use crate::prefs::{ModColumn, ModRows, Nav};
        let mut a = App::demo();
        for preset in Preset::ALL {
            a.apply(&Action::LayoutStyle { preset }).unwrap();
            assert_eq!(a.layout, preset.layout());
            assert_eq!(a.settings.prefs.nav, preset.nav());
            assert_eq!(a.settings.prefs.mod_rows, preset.rows());
            for column in ModColumn::ALL {
                assert_eq!(
                    a.settings.prefs.shows_column(column),
                    preset.columns().contains(&column),
                    "{preset:?} {column:?}"
                );
            }
        }
        a.apply(&Action::LayoutStyle {
            preset: Preset::RimSort,
        })
        .unwrap();
        assert_eq!(a.settings.prefs.nav, Nav::Tabs);
        assert!(a.layout.contains(&Panel::Overview));
        // Customize still tunes it, and Cancel puts the style's layout back.
        a.apply(&Action::Customize).unwrap();
        a.apply(&Action::LayoutStyle {
            preset: Preset::Mirrored,
        })
        .unwrap();
        assert!(Preset::Mirrored.matches_options(&a.settings.prefs));
        a.apply(&Action::CustomizeCancel).unwrap();
        assert_eq!(a.layout, Preset::RimSort.layout());
        assert!(Preset::RimSort.matches_options(&a.settings.prefs));
        // From another tab it shows the Mods tab, and the options can still be changed after.
        a.apply(&Action::Screen {
            screen: Screen::Downloads,
        })
        .unwrap();
        a.apply(&Action::LayoutStyle {
            preset: Preset::RimPy,
        })
        .unwrap();
        assert_eq!(a.screen, Screen::Mods);
        a.apply(&Action::ModRows {
            density: ModRows::Large,
        })
        .unwrap();
        assert_eq!(a.settings.prefs.mod_rows, ModRows::Large);
        assert!(
            a.settings.path.is_none(),
            "nothing of the player's is touched"
        );
    }

    #[test]
    fn back_retraces_screen_visits_and_settings_without_a_loop() {
        let mut a = App::demo();
        for screen in [Screen::Lists, Screen::Hub, Screen::Hub] {
            a.apply(&Action::Screen { screen }).unwrap();
        }
        a.apply(&Action::SettingsOpen).unwrap();
        a.apply(&Action::SettingsClose).unwrap();
        assert_eq!(a.screen, Screen::Hub);
        a.apply(&Action::ScreenBack).unwrap();
        assert_eq!(a.screen, Screen::Lists);
        a.apply(&Action::ScreenBack).unwrap();
        assert_eq!(a.screen, Screen::Mods);
        assert!(a.screen_history.is_empty());
    }

    #[test]
    fn simple_workspace_hides_secondary_columns_and_advanced_restores_them() {
        use crate::prefs::{ModColumn, Nav};
        let mut a = App::demo();
        a.settings.prefs.nav = Nav::Rail;
        a.settings.prefs.set_column(ModColumn::Size, true);
        a.settings.prefs.mod_rows = crate::prefs::ModRows::Large;
        let layout = a.layout.clone();
        a.apply(&Action::WorkspaceMode { simple: true }).unwrap();
        assert_eq!(a.layout, layout, "workspace mode leaves panel layout alone");
        assert_eq!(
            a.settings.prefs.nav,
            Nav::Rail,
            "navigation stays independent"
        );
        assert_eq!(a.settings.prefs.mod_rows, crate::prefs::ModRows::Large);
        assert!(a.settings.prefs.shows_column(ModColumn::Dependencies));
        assert!(!a.settings.prefs.shows_column(ModColumn::Author));
        assert!(!a.settings.prefs.shows_column(ModColumn::Version));
        assert!(!a.settings.prefs.shows_column(ModColumn::Load));
        assert!(!a.settings.prefs.shows_column(ModColumn::Size));
        a.apply(&Action::LayoutStyle {
            preset: Preset::RimSort,
        })
        .unwrap();
        assert!(
            a.settings.prefs.simple_workspace,
            "layout styles don't change workspace mode"
        );
        assert!(!a.settings.prefs.shows_column(ModColumn::Size));
        a.apply(&Action::WorkspaceMode { simple: false }).unwrap();
        assert_eq!(a.settings.prefs.nav, Nav::Rail);
        assert!(a.settings.prefs.shows_column(ModColumn::Size));
        assert_eq!(a.settings.prefs.mod_rows, crate::prefs::ModRows::Large);
        assert!(!a.settings.prefs.simple_workspace);
    }
}
