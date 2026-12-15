//! The assistant's tools. Each is a thin wrapper over code RimHub already has, or over one
//! `Action`. Every `Action` has a [`Class`] in [`class`], an exhaustive `match`: adding an
//! `Action` fails to compile until someone says what the model may do with it. The model never
//! gets a write: `read` tools return data, `ui` tools move the player's view, `propose` tools
//! make a card (see `proposals.rs`), and `never` Actions are not offered at all.
//!
//! [`call`] runs a tool for a backend (A4+) or a test, with the `App`. The file reads are in
//! `files.rs` and take no `App`, so a backend can run them off the window's thread.

use serde_json::{Value, json};

use super::files::{self, Files};
use super::redact::Redactor;
use crate::app::{Action, App};
use crate::layout::Screen;
use crate::model::Side;

/// What the model may do with an `Action`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Only moves the player's view.
    Ui,
    /// May be listed in a proposal; runs only when the player approves.
    Propose,
    /// Not offered.
    Never,
}

/// What a tool does, for the model and for `--describe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Read,
    Ui,
    Propose,
}

pub struct Tool {
    pub name: &'static str,
    pub kind: Kind,
    pub about: &'static str,
    pub schema: Value,
    /// For a `ui` tool, an example of the one Action it runs, which tests check is not `never`.
    pub action: Option<Value>,
}

/// Results are cut here (about 3k tokens) and say so.
const MAX_RESULT_CHARS: usize = 12_000;
/// Rows a listing tool returns at most per call.
const MAX_ROWS: usize = 60;
const LOG_LINES: usize = 200;
const LOG_LINE_CHARS: usize = 400;

pub fn class(action: &Action) -> Class {
    use Action as A;
    match action {
        A::Select { .. }
        | A::Filter { .. }
        | A::Inspect { .. }
        | A::Screen { .. }
        | A::LogsShowInMods
        | A::DetailsTab { .. } => Class::Ui,
        A::MoveBefore { .. }
        | A::MoveAfter { .. }
        | A::ActivateWithRequirements { .. }
        | A::DeactivateWithDependents { .. }
        | A::Sort
        | A::HuntStart => Class::Propose,
        // Everything else, listed so a new Action can't slip in unclassed.
        A::SelectMods { .. }
        | A::SelectAll { .. }
        | A::SelectClear
        | A::ActivateMods { .. }
        | A::DeactivateMods { .. }
        | A::MoveModsBefore { .. }
        | A::RecycleAsk { .. }
        | A::RecycleConfirm { .. }
        | A::RecycleCancel
        | A::AskFirst { .. }
        | A::Activate { .. }
        | A::Deactivate { .. }
        | A::Toggle { .. }
        | A::DeactivateForce { .. }
        | A::ActivateAllNeeded
        | A::FixModIssues { .. }
        | A::FindDependency { .. }
        | A::SelectRelated { .. }
        | A::DismissPrompt
        | A::DepsDependentsToggle
        | A::Nudge { .. }
        | A::ShowFiltered { .. }
        | A::ModsReread
        | A::SaveBackUp
        | A::Undo
        | A::Redo
        | A::Preset { .. }
        | A::WorkspaceMode { .. }
        | A::LayoutStyle { .. }
        | A::Open { .. }
        | A::Close { .. }
        | A::Dock { .. }
        | A::Maximize { .. }
        | A::Restore
        | A::SwipeSkip
        | A::SwipeAdd
        | A::SwipeRestart
        | A::SwipePhoto { .. }
        | A::Customize
        | A::CustomizeDone
        | A::CustomizeCancel
        | A::SetupExport { .. }
        | A::SetupImport { .. }
        | A::SetupUndo
        | A::Play
        | A::VersionsOptIn { .. }
        | A::VersionSnapshot { .. }
        | A::VersionRestore { .. }
        | A::VersionRestoreConfirm { .. }
        | A::VersionRestoreCancel
        | A::VersionRestoreUndo { .. }
        | A::VersionDelete { .. }
        | A::ResumeSave { .. }
        | A::PlayForce
        | A::PlayClose
        | A::PlaySave
        | A::PlaySort
        | A::PlayProblems
        | A::LaunchDirectly { .. }
        | A::LaunchArguments { .. }
        | A::GameResetUseLast
        | A::GameResetUseFile
        | A::StartupPage { .. }
        | A::Navigation { .. }
        | A::PatchHints { .. }
        | A::ModRows { .. }
        | A::ModColumn { .. }
        | A::ActiveOrder { .. }
        | A::ModColumnWidth { .. }
        | A::ModColumnsReset
        | A::WorkshopDestination { .. }
        | A::IssueStep { .. }
        | A::IgnoreAdvisories { .. }
        | A::IssuesAdvisoriesToggle
        | A::CollapseAll { .. }
        | A::LogsCopyTrace
        | A::Save
        | A::Revert
        | A::UseOutsideOrder
        | A::KeepMyOrder
        | A::SortPreview
        | A::SortApply
        | A::SortCancel
        | A::ListSnapshot
        | A::ListSave { .. }
        | A::ListLoad { .. }
        | A::EarlierRestore { .. }
        | A::HistoryTakeBack { .. }
        | A::ListDelete { .. }
        | A::HubRead { .. }
        | A::HubReadAll
        | A::HubScope { .. }
        | A::HubSources { .. }
        | A::HubUnreadOnly { .. }
        | A::HubSince { .. }
        | A::HubMore { .. }
        | A::HubOpen { .. }
        | A::HubMute { .. }
        | A::HubMutedList { .. }
        | A::HubSourcesMenu { .. }
        | A::HubSuggestions { .. }
        | A::HubForget
        | A::HubGitReleases { .. }
        | A::HubGitReleasesWorkshop { .. }
        | A::HubCopy { .. }
        | A::HubWorkshop { .. }
        | A::HubNews { .. }
        | A::HubRefresh { .. }
        | A::HubUpdate { .. }
        | A::SettingsPage { .. }
        | A::SettingsFind { .. }
        | A::SettingsReset { .. }
        | A::LaunchWayReset
        | A::VersionWarnings { .. }
        | A::HighContrast { .. }
        | A::FontPicker { .. }
        | A::FontSet { .. }
        | A::FilteredOut { .. }
        | A::LogsKept { .. }
        | A::SettingsFolderOpen { .. }
        | A::GameVerify
        | A::ModSettingsAsideAsk
        | A::ModSettingsAside
        | A::ModSettingsAsideCancel
        | A::OriginalListUse
        | A::UpdateChannel { .. }
        | A::UpdateEvery { .. }
        | A::ListRename { .. }
        | A::ListExport { .. }
        | A::ListAdd { .. }
        | A::ListImport { .. }
        | A::ListOpenFile { .. }
        | A::ListSaveFile { .. }
        | A::ListAddToOrder { .. }
        | A::ListQueueMissing
        | A::ListPendingDismiss
        | A::ListNew { .. }
        | A::RentryAsk
        | A::RentryCancel
        | A::RentryPublish
        | A::RentryCopy { .. }
        | A::RentryDismiss
        | A::ListCompare { .. }
        | A::ListCompareClose
        | A::ListCompareShowAll { .. }
        | A::ListReference { .. }
        | A::InactiveOrder { .. }
        | A::NewSeen
        | A::FilterRemove { .. }
        | A::NewShow { .. }
        | A::NewActivate
        | A::PaletteOpen { .. }
        | A::PaletteClose
        | A::PaletteRun { .. }
        | A::OpenFolder { .. }
        | A::OpenWorkshop { .. }
        | A::CopyToLocal { .. }
        | A::CopyToLocalConfirm { .. }
        | A::CopyToLocalCancel
        | A::DownloadsPaste { .. }
        | A::DownloadsSubscribe { .. }
        | A::AddRequirements { .. }
        | A::ReplacementAdd { .. }
        | A::ReplacementShow { .. }
        | A::SteamCmdAsk
        | A::SteamCmdCancel
        | A::SteamCmdInstall
        | A::SteamCmdHelp
        | A::DownloadsStart
        | A::DownloadsRetry { .. }
        | A::DownloadsCancel { .. }
        | A::DownloadsClearFinished
        | A::DownloadsSection { .. }
        | A::ChangedOpen
        | A::ChangedFilter { .. }
        | A::ChangedPage { .. }
        | A::ChangedShow { .. }
        | A::ChangedOpenNotes { .. }
        | A::ChangedFetchNotes
        | A::ModUpdatesCheck
        | A::ModUpdatesOpen
        | A::ModUpdatesAuto { .. }
        | A::ModUpdatesEvery { .. }
        | A::ModUpdate { .. }
        | A::ModUpdateAll
        | A::ModUpdateGroup { .. }
        | A::ModUpdatesTrack
        | A::ModUpdatesFold { .. }
        | A::ModUpdatesStartSteam
        | A::ModUpdatesShow { .. }
        | A::LanguageSet { .. }
        | A::ThemeSet { .. }
        | A::TextSize { .. }
        | A::UiScale { .. }
        | A::ReduceMotion { .. }
        | A::SidebarCompact { .. }
        | A::SettingsOpen
        | A::SettingsClose
        | A::LogsOpen { .. }
        | A::LogsGenerate { .. }
        | A::LogsFilter { .. }
        | A::LogsPin { .. }
        | A::LogsHistory
        | A::LogsSource
        | A::LogsPage { .. }
        | A::LogsSelectGroup { .. }
        | A::LogsSelectLine { .. }
        | A::LogsSelectRange { .. }
        | A::LogsClearSelection
        | A::LogsCopySelection
        | A::LogsView { .. }
        | A::LogsOnlyMod { .. }
        | A::LogsEveryMod
        | A::LogsPick { .. }
        | A::LogsWrapTrace { .. }
        | A::LogsWrapLines { .. }
        | A::LogsFilterErrors { .. }
        | A::LogsToggleRun { .. }
        | A::LogsSelectMod { .. }
        | A::LogsSinceList { .. }
        | A::LogsListFold { .. }
        | A::LogsUseList { .. }
        | A::LogsReread
        | A::LogsOpenFile
        | A::LogsCopyPath
        | A::LogsCopyLine { .. }
        | A::LogsLineMenu { .. }
        | A::LogsGoToMod { .. }
        | A::FirstRunShow { .. }
        | A::FirstRunStep { .. }
        | A::FirstRunFolder { .. }
        | A::FirstRunStart
        | A::TourStart
        | A::TourStep { .. }
        | A::TourSkip
        | A::TourDone
        | A::HuntAnswer { .. }
        | A::HuntCancel
        | A::HuntDropFound
        | A::HuntOpenBackups
        | A::SavesGallery { .. }
        | A::SavesRead
        | A::SavesSelect { .. }
        | A::SavesFilter { .. }
        | A::SavesFolder { .. }
        | A::SavesShowAll { .. }
        | A::SavesOverview
        | A::SavesUseList { .. }
        | A::SavesKeepList { .. }
        | A::SavesOpenFolder
        | A::SavesOpenVersions { .. }
        | A::SavesOpenMap { .. }
        | A::StatsRead
        | A::StatsStop
        | A::StatsSelect { .. }
        | A::StatsExcludeWorld { .. }
        | A::StatsExcludeSave { .. }
        | A::StatsShowExcluded { .. }
        | A::StatsShowAllSaves { .. }
        | A::StatsAllMods { .. }
        | A::StatsShowMod { .. }
        | A::ModSettingsScan
        | A::ModSettingsFilter { .. }
        | A::ModSettingsShow { .. }
        | A::ModSettingsOpenFolder
        | A::ModSettingsCopyPath { .. }
        | A::ModSettingsSetAsideAsk { .. }
        | A::ModSettingsSetAside { .. }
        | A::ModSettingsSearch { .. }
        | A::ModSettingsOpen { .. }
        | A::ModSettingsEdit { .. }
        | A::ModSettingsResetField { .. }
        | A::ModSettingsAddItem { .. }
        | A::ModSettingsRemoveItem { .. }
        | A::ModSettingsOnlyChanged { .. }
        | A::ModSettingsField { .. }
        | A::ModSettingsRawToggle
        | A::ModSettingsDiscard
        | A::ModSettingsSave
        | A::TimelapseScan
        | A::TimelapseGet
        | A::TimelapsePreset { .. }
        | A::TimelapseField { .. }
        | A::TimelapseFramesFolder { .. }
        | A::TimelapseOpenFramesFolder
        | A::TimelapseApply
        | A::TimelapseKeepReloaded { .. }
        | A::TimelapseIncludeManual { .. }
        | A::TimelapseNew { .. }
        | A::TimelapseOpen { .. }
        | A::TimelapseClose
        | A::TimelapseProject { .. }
        | A::TimelapseRenderPreset { .. }
        | A::TimelapseEdit { .. }
        | A::TimelapseLeaveOut { .. }
        | A::TimelapseSeek { .. }
        | A::TimelapseStep { .. }
        | A::TimelapseFocus { .. }
        | A::TimelapsePlay { .. }
        | A::TimelapseLoop { .. }
        | A::TimelapsePrepare
        | A::TimelapsePrepareCancel
        | A::TimelapseFfmpegFind
        | A::TimelapseFfmpegPath { .. }
        | A::TimelapseFfmpegGet
        | A::TimelapseFfmpegCancel
        | A::TimelapseFfmpegRemove
        | A::TimelapseOut { .. }
        | A::TimelapseExport
        | A::TimelapseExportCancel
        | A::TimelapseMadeOpen
        | A::TimelapseMadeShow
        | A::ProfileCapture { .. }
        | A::ProfileReview { .. }
        | A::ProfileStore
        | A::ModpackExportAsk
        | A::ModpackDraftEdit { .. }
        | A::ModpackDraftSave
        | A::ModpackDraftOpen { .. }
        | A::ModpackDraftRefresh
        | A::ModpackExportToggle { .. }
        | A::ModpackExportMod { .. }
        | A::ModpackExportMods { .. }
        | A::ModpackExportCancel
        | A::ModpackExportTo { .. }
        | A::ModpackImportFrom { .. }
        | A::ModpackImportToggle { .. }
        | A::ModpackMissingToggle { .. }
        | A::ModpackGetMissing
        | A::ModpackCopyLinks
        | A::ModpackImportCancel
        | A::ModpackImportConfirm
        | A::SavesOpenBackups
        | A::FindQuery { .. }
        | A::FindStart { .. }
        | A::FindCancel
        | A::FindWhere { .. }
        | A::FindSwitch { .. }
        | A::FindTypes { .. }
        | A::FindPreviewQuery { .. }
        | A::FindFilter { .. }
        | A::FindPick { .. }
        | A::FindSelect { .. }
        | A::FindStep { .. }
        | A::FindFold { .. }
        | A::FindOpenResult
        | A::FindOpenFolder
        | A::FindShowInMods
        | A::FindCopyLine
        | A::FindCopyPath
        | A::FindPreviewStep { .. }
        | A::FindPreviewWrap { .. }
        | A::FindSide { .. }
        | A::FindRecent { .. }
        | A::FindShowMods
        | A::UpdateAuto { .. }
        | A::UpdateCheck
        | A::UpdateInstall
        | A::UpdateDismiss
        | A::CommunityFetch
        | A::DatabaseToggle { .. }
        | A::ReportsAsk { .. }
        | A::SurveyOpen
        | A::SurveyNow
        | A::SurveyDismiss { .. }
        | A::SurveyCancel
        | A::ReportsNote
        | A::ReportsUrl { .. }
        | A::SurveyPreview
        | A::SurveyBack
        | A::SurveySend
        | A::ReportsForgetInstall { .. }
        | A::ReportsInstallHash { .. }
        | A::SurveyAnswer { .. }
        | A::SurveyShowAll
        | A::SurveySearch { .. }
        | A::AnswersOpen
        | A::AnswersQueue { .. }
        | A::AnswersQueueClear
        | A::ModAnswer { .. }
        | A::AnswersSearch { .. }
        | A::AnswersFilter { .. }
        | A::AnswersSort { .. }
        | A::UserRuleAdd { .. }
        | A::UserRuleRemove { .. }
        | A::UserRulePick { .. }
        | A::NoteSet { .. }
        | A::NoteEdit { .. }
        | A::NoteCancel
        | A::ModColour { .. }
        | A::ModGroupAsk { .. }
        | A::ModGroup { .. }
        | A::ModGroupCancel
        | A::WarnAgain { .. }
        | A::HideFile { .. }
        | A::UnhideFile { .. }
        | A::UnhideAll { .. }
        | A::CopyUse { .. }
        | A::CopyRemoveAsk { .. }
        | A::CopyRemoveConfirm
        | A::CopyRemoveCancel
        | A::Unsubscribe { .. }
        | A::UnsubscribeConfirm
        | A::UnsubscribeCancel
        | A::ConfirmDontAsk { .. }
        | A::ConfirmYes
        | A::ConfirmNo
        | A::AskBefore { .. }
        | A::UserRuleFix { .. }
        | A::UserRulesImport
        | A::RimSortTagsImport
        | A::RimSortTagsUndo
        | A::ReplacementOpen { .. }
        | A::ReplacementIgnore { .. }
        | A::WorkshopBookmark
        | A::WorkshopRecall { .. }
        | A::WorkshopForget { .. }
        | A::WorkshopQuery { .. }
        | A::WorkshopSearch { .. }
        | A::WorkshopSort { .. }
        | A::WorkshopTag { .. }
        | A::WorkshopDlc { .. }
        | A::WorkshopClear { .. }
        | A::WorkshopSwitch { .. }
        | A::WorkshopMore
        | A::WorkshopDescription { .. }
        | A::WorkshopSelect { .. }
        | A::WorkshopRelated { .. }
        | A::WorkshopBack
        | A::WorkshopAdd { .. }
        | A::WorkshopSaveList { .. }
        | A::WorkshopWatch { .. }
        | A::WorkshopOpenPage { .. }
        | A::WorkshopFilters { .. }
        | A::WorkshopDatabaseDownload
        | A::WorkshopKeyKeep { .. }
        | A::WorkshopKeyForget
        | A::TexturesRead
        | A::ModTextureConflicts { .. }
        | A::TexturesStop
        | A::TexturesPart { .. }
        | A::TexturesFilter { .. }
        | A::TexturesPair { .. }
        | A::TexturesSelect { .. }
        | A::TexturesStep { .. }
        | A::TexturesLook { .. }
        | A::TexturesSplit { .. }
        | A::TexturesZoom { .. }
        | A::TexturesPan { .. }
        | A::TexturesResetView
        | A::TexturesKeep { .. }
        | A::TexturesAllMods { .. }
        | A::TexturesPick { .. }
        | A::TexturesConvert { .. }
        | A::TexturesRebuild
        | A::TexturesRemove { .. }
        | A::TexturesSkip { .. }
        | A::TexturesAudit
        | A::TexturesFindSpare
        | A::TexturesCloseFound
        | A::TexturesFold { .. }
        | A::TexturesAsk { .. }
        | A::TexturesConfirm
        | A::TexturesCancelAsk
        | A::TexturesReplacePick { .. }
        | A::TexturesReplaceFold { .. }
        | A::TexturesBoost { .. }
        | A::GalleryOpen { .. }
        | A::GalleryStep { .. }
        | A::GalleryGo { .. }
        | A::GalleryWorkshop
        | A::GalleryClose
        | A::ModMenu { .. }
        | A::TagMenu { .. }
        | A::TagFold { .. }
        | A::TagTakeOff { .. }
        | A::OpenLink { .. }
        | A::ModOpenPage { .. }
        | A::ModWorkshopPage { .. }
        | A::ModCopy { .. }
        | A::ModGitPage { .. }
        | A::ModGitUpdate { .. }
        | A::ModUntag { .. }
        | A::ModVersionIgnore { .. }
        | A::LatestFetch { .. }
        | A::DetailsFiling { .. }
        | A::SelectInvert { .. }
        | A::ShortcutsOpen
        | A::ShortcutsClose
        | A::NoticesOpen
        | A::NoticesClose
        | A::NoticesClear
        | A::ReportProblem
        | A::LastStartOpen
        | A::ModColumnMove { .. }
        | A::AssistantApprove { .. }
        | A::AssistantApproveOnly { .. }
        | A::AssistantDismiss { .. }
        | A::AssistantView { .. }
        | A::AssistantUse { .. }
        | A::AssistantSwitch
        | A::AssistantConsent { .. }
        | A::AssistantUrl { .. }
        | A::AssistantModel { .. }
        | A::AssistantSetKey { .. }
        | A::AssistantForgetKey
        | A::AssistantAsk { .. }
        | A::AssistantStop
        | A::AssistantNew
        | A::AssistantRemove { .. }
        | A::AssistantDetach { .. }
        | A::AssistantHistory { .. }
        | A::AssistantForgetHistory
        | A::AssistantLaunch
        | A::AssistantPreview { .. }
        | A::AssistantRetry
        | A::AssistantSteps { .. }
        | A::AssistantAskAbout { .. }
        | A::AssistantReviewMode { .. }
        | A::AssistantReviewNow
        | A::AssistantReviewsPerDay { .. }
        | A::AssistantFloat { .. }
        | A::AssistantFloatSize { .. }
        | A::AssistantBubbleCorner { .. }
        | A::TimelapseRenameStart
        | A::TimelapseRenameSave
        | A::TimelapseRenameCancel
        | A::ScreenBack
        | A::ListsSection { .. }
        | A::AssistantBubble { .. } => Class::Never,
    }
}

fn tool(name: &'static str, kind: Kind, about: &'static str, schema: Value) -> Tool {
    Tool {
        name,
        kind,
        about,
        schema,
        action: None,
    }
}

fn ui_tool(name: &'static str, about: &'static str, schema: Value, action: Value) -> Tool {
    Tool {
        action: Some(action),
        ..tool(name, Kind::Ui, about, schema)
    }
}

fn object(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required })
}

/// Every tool offered, in the order `--describe` lists them.
pub fn list() -> Vec<Tool> {
    let id = json!({ "type": "string", "description": "A mod's shown name, package ID or #uid" });
    let page = json!({ "type": "integer", "minimum": 0 });
    let mut tools = vec![
        tool(
            "state",
            Kind::Read,
            "The game version, counts, the selected mod and the open screen.",
            object(json!({}), &[]),
        ),
        tool(
            "list_mods",
            Kind::Read,
            "Mods matching a filter (name, package ID or author), 60 at most per call, paged with `from`.",
            object(
                json!({ "filter": {"type": "string"}, "side": {"enum": ["active", "inactive"]}, "from": page }),
                &[],
            ),
        ),
        tool(
            "mod_info",
            Kind::Read,
            "One mod: its place, author, requirements, order rules and problems.",
            object(json!({ "id": id }), &["id"]),
        ),
        tool(
            "load_order",
            Kind::Read,
            "The active load order as package IDs, paged.",
            object(
                json!({ "from": page, "len": {"type": "integer", "maximum": 500} }),
                &[],
            ),
        ),
        tool(
            "problems",
            Kind::Read,
            "What the load order's Issues view lists.",
            object(json!({}), &[]),
        ),
        tool(
            "log_errors",
            Kind::Read,
            "The loaded log's error groups; with `group`, one group's lines and trace.",
            object(json!({ "group": page }), &[]),
        ),
        tool(
            "log_lines",
            Kind::Read,
            "Lines `from` (0-based) up to `to` (exclusive) of the loaded Player.log, 200 at most.",
            object(json!({ "from": page, "to": page }), &["from", "to"]),
        ),
        tool(
            "mod_files",
            Kind::Read,
            "Files in a mod's folder matching a glob (`**/*.xml`), 500 at most.",
            object(json!({ "id": id, "glob": {"type": "string"} }), &["id"]),
        ),
        tool(
            "read_mod_file",
            Kind::Read,
            "Text of a file inside a mod's folder (xml, txt, md, json, cs), 64 KB per call; pass `from` to page.",
            object(
                json!({ "id": id, "path": {"type": "string"}, "from": page, "len": {"type": "integer", "maximum": files::MAX_READ} }),
                &["id", "path"],
            ),
        ),
        tool(
            "find_def",
            Kind::Read,
            "Which mods define or patch a def.",
            object(json!({ "def_name": {"type": "string"} }), &["def_name"]),
        ),
        tool(
            "read_skill",
            Kind::Read,
            "A skill's text by name (the system prompt lists them).",
            object(json!({ "name": {"type": "string"} }), &["name"]),
        ),
        ui_tool(
            "select",
            "Select a mod so the player sees it.",
            object(json!({ "name": id }), &["name"]),
            json!({"do": "select", "name": "x"}),
        ),
        ui_tool(
            "filter",
            "Set the Mods filter text.",
            object(json!({ "text": {"type": "string"} }), &["text"]),
            json!({"do": "filter", "text": "x"}),
        ),
        ui_tool(
            "inspect",
            "Switch the inspector's view.",
            object(json!({ "view": {"type": "string"} }), &["view"]),
            json!({"do": "inspect", "view": "issues"}),
        ),
        ui_tool(
            "screen",
            "Go to the Mods, Logs or Lists screen.",
            object(json!({ "screen": {"type": "string"} }), &["screen"]),
            json!({"do": "screen", "screen": "mods"}),
        ),
        ui_tool(
            "logs_show_in_mods",
            "Show the selected log group's mods on the Mods screen.",
            object(json!({}), &[]),
            json!({"do": "logs_show_in_mods"}),
        ),
        ui_tool(
            "details_tab",
            "Switch the Details tab.",
            object(json!({ "tab": {"type": "string"} }), &["tab"]),
            json!({"do": "details_tab", "tab": "order"}),
        ),
    ];
    tools.extend(super::proposals::tools());
    tools
}

/// `--describe`'s `assistant_tools`: names, classes, schemas.
pub fn describe() -> Value {
    Value::Array(
        list()
            .into_iter()
            .map(|t| {
                json!({ "name": t.name, "class": match t.kind {
                    Kind::Read => "read", Kind::Ui => "ui", Kind::Propose => "propose",
                }, "about": t.about, "schema": t.schema })
            })
            .collect(),
    )
}

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("`{key}` is required (text)"))
}

fn number(args: &Value, key: &str) -> Result<Option<u64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("`{key}` must be a whole number")),
    }
}

pub(super) fn mod_of(app: &App, name: &str) -> Result<u32, String> {
    app.find(name)
        .ok_or_else(|| format!("No mod is named {name:?}"))
}

/// A mod's files: its folder when installed, else the text made up for it (made when read).
/// Only looks the folder up; nothing is read from the disk here.
pub fn files_of(app: &App, uid: u32) -> Files {
    let folder = app
        .mods
        .get(uid)
        .and_then(|m| m.installed)
        .zip(app.game.as_ref())
        .and_then(|(at, game)| game.library.get(at))
        .map(|installed| installed.path.clone());
    match folder {
        Some(dir) => Files::Dir(dir),
        None => Files::MadeUp(
            uid,
            app.mods.get(uid).map_or(String::new(), |m| m.name.clone()),
        ),
    }
}

fn mod_row(app: &App, uid: u32) -> Value {
    let m = app.mods.get(uid);
    let place = app.mods.place(uid);
    json!({
        "uid": uid, "name": m.map_or("", |m| m.name.as_str()), "id": m.map_or("", |m| m.id.as_str()),
        "side": place.map(|(s, _)| if s == Side::Active { "active" } else { "inactive" }),
        "position": place.map(|(_, at)| at),
    })
}

/// A result that fits the budget, or a note that it was cut.
fn fit(value: Value) -> Value {
    let text = value.to_string();
    if text.len() <= MAX_RESULT_CHARS {
        return value;
    }
    let mut end = MAX_RESULT_CHARS;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    json!({ "trimmed": true, "note": "Result cut to fit; ask for a narrower range.", "partial": &text[..end] })
}

/// What a tool call gives back: the answer, or file work to run off the window's thread.
pub enum Outcome {
    Done(Value),
    Job(Job),
}

/// File reads for a tool, with everything they need and nothing of the `App`: a backend runs
/// it on a worker thread (`Job::run`) and sends the result on.
pub struct Job {
    work: Work,
}

enum Work {
    ModFiles {
        files: Files,
        glob: String,
    },
    ReadModFile {
        files: Files,
        path: String,
        from: u64,
        len: usize,
    },
    FindDef {
        def: String,
        mods: Vec<(Value, Files)>,
    },
}

impl Job {
    /// Does the file I/O. Call it off the window's thread.
    pub fn run(self) -> Result<Value, String> {
        fit_result(match self.work {
            Work::ModFiles { files, glob } => {
                let (found, cut) = files.list(&glob)?;
                Ok(json!({ "files": found, "trimmed": cut }))
            }
            Work::ReadModFile {
                files,
                path,
                from,
                len,
            } => serde_json::to_value(files.read(&path, from, len)?).map_err(|e| e.to_string()),
            Work::FindDef { def, mods } => {
                let (mut found, mut trimmed) = (Vec::new(), false);
                let mut budget = files::DEF_BYTES;
                'mods: for (row, files) in mods {
                    if budget == 0 {
                        trimmed = true;
                        break;
                    }
                    for hit in files.made().find_def(&def, &mut budget) {
                        if found.len() >= 50 {
                            trimmed = true;
                            break 'mods;
                        }
                        found.push(json!({ "mod": row, "file": hit.file, "kind": hit.kind, "line": hit.line }));
                    }
                }
                Ok(json!({ "def_name": def, "found": found, "trimmed": trimmed }))
            }
        })
    }
}

fn fit_result(r: Result<Value, String>) -> Result<Value, String> {
    r.map(fit)
}

/// The screens the model may go to: showing them reads nothing from the disk and starts nothing.
const SCREENS: [Screen; 3] = [Screen::Mods, Screen::Logs, Screen::Lists];

/// Runs a tool. A `ui` tool moves the view; a `propose` tool adds a card; nothing here writes
/// and nothing touches the disk: file reads come back as a [`Job`].
pub fn call(app: &mut App, name: &str, args: &Value) -> Result<Outcome, String> {
    let tool = list()
        .into_iter()
        .find(|t| t.name == name)
        .ok_or_else(|| format!("No tool is named {name:?}"))?;
    match tool.kind {
        Kind::Ui => {
            let mut action = args.clone();
            let obj = action
                .as_object_mut()
                .ok_or("The arguments must be an object")?;
            obj.insert("do".into(), json!(name));
            let action: Action = serde_json::from_value(action).map_err(|e| e.to_string())?;
            if class(&action) != Class::Ui {
                return Err("That action is not offered".into());
            }
            // Other screens read the disk or the network when they open.
            if let Action::Screen { screen } = &action
                && !SCREENS.contains(screen)
            {
                return Err("Only the Mods, Logs and Lists screens can be shown".into());
            }
            app.apply(&action)?;
            Ok(Outcome::Done(json!({ "ok": true, "said": app.notice })))
        }
        Kind::Propose => super::proposals::call(app, name, args).map(|v| Outcome::Done(fit(v))),
        Kind::Read => match name {
            "mod_files" | "read_mod_file" | "find_def" => job(app, name, args).map(Outcome::Job),
            _ => read(app, name, args).map(|v| Outcome::Done(fit(v))),
        },
    }
}

/// [`call`] with a job run in place: for tests and headless use, never the window's thread.
pub fn call_now(app: &mut App, name: &str, args: &Value) -> Result<Value, String> {
    match call(app, name, args)? {
        Outcome::Done(v) => Ok(v),
        Outcome::Job(job) => job.run(),
    }
}

/// A tool's result as the model sees it: always redacted, errors included. Everything a
/// backend sends back goes through here.
pub fn result_for_model(redactor: &mut Redactor, result: Result<Value, String>) -> Value {
    match result {
        Ok(v) => redactor.redact_json(&v),
        Err(why) => json!({ "error": redactor.redact(&why) }),
    }
}

fn job(app: &App, name: &str, args: &Value) -> Result<Job, String> {
    let work = match name {
        "mod_files" => {
            let glob = args.get("glob").and_then(Value::as_str).unwrap_or("**");
            files::check_glob(glob)?;
            Work::ModFiles {
                files: files_of(app, mod_of(app, text(args, "id")?)?),
                glob: glob.to_owned(),
            }
        }
        "read_mod_file" => Work::ReadModFile {
            files: files_of(app, mod_of(app, text(args, "id")?)?),
            path: text(args, "path")?.to_owned(),
            from: number(args, "from")?.unwrap_or(0),
            len: number(args, "len")?.map_or(files::MAX_READ, |l| l as usize),
        },
        _ => {
            let def = text(args, "def_name")?.trim();
            if def.is_empty() || def.chars().count() > 200 {
                return Err("`def_name` must be a def's name (1 to 200 characters)".into());
            }
            let mods = [Side::Active, Side::Inactive]
                .into_iter()
                .flat_map(|s| app.mods.list(s).iter().copied())
                .map(|uid| (mod_row(app, uid), files_of(app, uid)))
                .collect();
            Work::FindDef {
                def: def.to_owned(),
                mods,
            }
        }
    };
    Ok(Job { work })
}

fn read(app: &mut App, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "state" => {
            let (errors, advisories) = app.issues();
            Ok(json!({
                "game_version": app.game.as_ref().map(|g| g.library.game_version.clone()),
                "screen": app.screen,
                "active": app.mods.list(Side::Active).len(),
                "inactive": app.mods.list(Side::Inactive).len(),
                "selected": app.selected.map(|u| mod_row(app, u)),
                "errors": errors.len(), "advisories": advisories.len(),
                "unsaved_changes": app.mods.changes(),
            }))
        }
        "list_mods" => {
            let filter = args
                .get("filter")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let sides: Vec<Side> = match args.get("side").and_then(Value::as_str) {
                Some("active") => vec![Side::Active],
                Some("inactive") => vec![Side::Inactive],
                _ => vec![Side::Active, Side::Inactive],
            };
            let from = number(args, "from")?.unwrap_or(0) as usize;
            let matching: Vec<u32> = sides
                .into_iter()
                .flat_map(|s| app.mods.list(s).iter().copied())
                .filter(|&u| {
                    app.mods.get(u).is_some_and(|m| {
                        filter.is_empty()
                            || m.name.to_lowercase().contains(&filter)
                            || m.id.to_lowercase().contains(&filter)
                            || m.author.to_lowercase().contains(&filter)
                    })
                })
                .collect();
            let rows: Vec<Value> = matching
                .iter()
                .skip(from)
                .take(MAX_ROWS)
                .map(|&u| mod_row(app, u))
                .collect();
            let next = from + rows.len();
            Ok(json!({ "total": matching.len(), "mods": rows,
                       "trimmed": next < matching.len(), "next_from": (next < matching.len()).then_some(next) }))
        }
        "mod_info" => {
            let uid = mod_of(app, text(args, "id")?)?;
            let info = app.info(uid).unwrap_or_default();
            let (errors, _) = app.issues();
            let problems: Vec<String> = errors
                .iter()
                .filter(|p| p.uid == uid)
                .map(|p| p.text.clone())
                .collect();
            let m = app.mods.get(uid);
            let short: String = info.description.chars().take(600).collect();
            Ok(json!({
                "mod": mod_row(app, uid),
                "author": m.map(|m| m.author.clone()), "version": m.map(|m| m.version.clone()),
                "source": info.source, "supported_versions": info.versions,
                "requires": info.requires.iter().map(|n| n.name.clone()).collect::<Vec<_>>(),
                "load_after": info.load_after, "load_before": info.load_before,
                "incompatible": info.incompatible, "problems": problems,
                "description": short, "description_cut": info.description.chars().count() > 600,
            }))
        }
        "load_order" => {
            let from = number(args, "from")?.unwrap_or(0) as usize;
            let len = (number(args, "len")?.unwrap_or(200) as usize).clamp(1, 500);
            let active = app.mods.list(Side::Active);
            let rows: Vec<String> = active
                .iter()
                .skip(from)
                .take(len)
                .map(|&u| {
                    let m = app.mods.get(u);
                    m.map(|m| {
                        if m.id.is_empty() {
                            m.name.clone()
                        } else {
                            m.id.clone()
                        }
                    })
                    .unwrap_or_default()
                })
                .collect();
            let next = from + rows.len();
            Ok(json!({ "total": active.len(), "from": from, "order": rows,
                       "next_from": (next < active.len()).then_some(next) }))
        }
        "problems" => {
            let (errors, advisories) = app.issues();
            let row = |p: &crate::model::Problem| json!({ "kind": p.kind, "mod": app.mods.get(p.uid).map(|m| m.name.clone()), "text": p.text });
            Ok(json!({
                "errors": errors.iter().take(50).map(row).collect::<Vec<_>>(),
                "errors_total": errors.len(),
                "advisories": advisories.len(),
            }))
        }
        "log_errors" => {
            let log = app
                .logs
                .loaded
                .clone()
                .ok_or("No log is loaded: the player has to open the Logs screen first")?;
            match number(args, "group")? {
                None => Ok(json!({
                    "log": log.name, "version": log.version, "errors": log.errors, "warnings": log.warnings,
                    "groups_total": log.groups.len(),
                    "groups": log.groups.iter().enumerate().take(20).map(|(i, g)| json!({
                        "group": i, "title": g.title_and_detail().0, "count": g.count, "line": g.line,
                        "mods": g.mods, "package_ids": g.ids,
                    })).collect::<Vec<_>>(),
                })),
                Some(i) => {
                    let g = log
                        .groups
                        .get(i as usize)
                        .ok_or_else(|| format!("No error group {i}"))?;
                    Ok(json!({
                        "group": i, "head": g.head, "count": g.count, "line": g.line,
                        "mods": g.mods, "package_ids": g.ids,
                        "trace": g.trace.iter().take(40).collect::<Vec<_>>(),
                        "trace_cut": g.trace.len() > 40,
                    }))
                }
            }
        }
        "log_lines" => {
            let log = app.logs.loaded.clone().ok_or("No log is loaded")?;
            // Only the game's current or previous log, or a made-up one.
            if let Some(file) = &log.file {
                let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !matches!(name, "Player.log" | "Player-prev.log") {
                    return Err("Only Player.log and Player-prev.log can be read".into());
                }
            }
            let from = number(args, "from")?.unwrap_or(0) as usize;
            let to = number(args, "to")?.unwrap_or(0) as usize;
            let to = to.min(log.lines()).min(from.saturating_add(LOG_LINES));
            if from >= to {
                return Err(format!("No lines there: the log has {} lines", log.lines()));
            }
            Ok(json!({
                "from": from, "to": to, "total": log.lines(),
                "lines": (from..to).map(|i| crate::logs::cut(log.line(i), LOG_LINE_CHARS).into_owned()).collect::<Vec<_>>(),
            }))
        }
        "read_skill" => super::skills::read(args),
        _ => Err(format!("No tool is named {name:?}")),
    }
}
