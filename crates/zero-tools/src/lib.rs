pub mod apps;
pub mod confirm;
pub mod desktop;
pub mod dispatch;
mod dispatch_code;
mod dispatch_desktop;
pub mod terminal;
pub mod types;
pub mod vim;
pub mod vscode;

pub use apps::search_local_items;
pub use confirm::{execute_confirmed, is_confirmation_no, is_confirmation_yes};
pub use desktop::{
    SnapPosition, WindowInfo, arrange_side_by_side, browser_tab_action, close_window_by_query,
    desktop_context_spoken, desktop_context_summary, find_window_by_query, focus_window,
    humanize_window_title, list_open_windows, snap_window, type_into_app,
};
pub use dispatch::try_dispatch;
pub use terminal::{
    CommandSafety, PcAnalysisReport, SuggestedAction, TerminalOutput, classify_command,
    collect_pc_analysis, parse_suggestion_pick, quick_terminal_command, run_powershell_captured,
};
pub use types::{DispatchOutcome, PendingAction, PendingActionKind, ToolContext};
pub use vim::{
    CodeEditor, VimIntent, VolumeAction, apply_system_volume, find_and_jump_in_vim,
    is_iterative_code_edit_intent, lock_windows_workstation, open_in_browser, open_in_terminal_vim,
    open_vimdiff_in_terminal, open_zero_space_terminal, parse_vim_intent, read_windows_clipboard,
    resolve_user_system_path, resolve_vim_cli, resolve_windows_terminal,
    resolve_zero_space_project, write_code_and_open_vim,
};
pub use vscode::{
    CodeMatch, ProjectKind, VscodeIntent, detect_project_kind, find_code_target,
    inspect_repository, open_diff_in_vscode, open_in_vscode, parse_vscode_intent,
    resolve_project_root, resolve_vscode_cli, run_project_tests, sanitize_code_path,
    search_codebase, strip_code_fences, summarize_test_output, write_code_file_and_open,
};
