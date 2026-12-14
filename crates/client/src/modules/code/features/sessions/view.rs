//! The main pane, with the new-session form or the output of the selected session, and the
//! session list in the sidebar.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{
    Action, AnyElement, App, AsyncApp, ClickEvent, Context, Entity, FocusHandle, FontWeight,
    IntoElement, PathPromptOptions, Pixels, Render, SharedString, Window, div, prelude::*, px,
};
use hexe_shared::RUNNER_NAME;
use hexe_shared::protocol::sessions::SessionStartParams;
use rustcn::prelude::*;

use super::actions::{ChooseProjectFolder, ShowNewSessionForm, ShowSession, StartSession};
use super::handler::{self, SessionEvents, StartError, StartedSession};
use super::state::{
    OutputEntry, OutputKind, SLOW_START_AFTER, SessionStatus, SessionSummary, SessionsState,
    StartId,
};
use crate::rpc::Endpoint;

/// The widest the new-session form gets.
const FORM_WIDTH: Pixels = px(560.);

/// The tallest the first message field gets before its text scrolls.
const PROMPT_MAX_HEIGHT: Pixels = px(240.);

/// The form that starts a session: a project folder and a first message.
#[derive(Debug)]
pub struct NewSessionView {
    state: Entity<SessionsState>,
    runner: Entity<Endpoint>,
    project_path: Entity<InputState>,
    prompt: Entity<TextareaState>,
    focus_handle: FocusHandle,
}

impl NewSessionView {
    /// An empty form that starts sessions on `runner` and redraws when `state` changes.
    pub fn new(
        state: Entity<SessionsState>,
        runner: Entity<Endpoint>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            runner,
            project_path: cx.new(InputState::new),
            prompt: cx.new(TextareaState::new),
            focus_handle: cx.focus_handle(),
        }
    }

    /// Validates the form, asks the runner to start the session in the background and shows the
    /// outcome.
    fn start_session(&mut self, _: &StartSession, _: &mut Window, cx: &mut Context<Self>) {
        let params = match self.validated_form(cx) {
            Ok(params) => params,
            Err(error) => return self.update_state(cx, |state| state.show_error(error)),
        };
        if let Some(start) = self.update_state(cx, SessionsState::begin_start) {
            self.start_in_background(start, params, cx);
            self.mark_slow_after_a_while(start, cx);
        }
    }

    /// The params of `sessions/start` for what the form holds.
    fn validated_form(&self, cx: &App) -> Result<SessionStartParams, handler::InvalidInput> {
        let project_path = self.project_path.read(cx).text();
        let prompt = self.prompt.read(cx).text();
        handler::validate(&project_path, &prompt)
    }

    /// Asks the runner to start the session with `params` and shows the outcome when it
    /// answers, however long that takes. A started session clears the first message, so a second
    /// Start does not start the same session again. Then shows the session's events as they
    /// arrive.
    fn start_in_background(
        &self,
        start: StartId,
        params: SessionStartParams,
        cx: &mut Context<Self>,
    ) {
        let connection = self.runner.read(cx).connection().cloned();
        let (state, prompt) = (self.state.clone(), self.prompt.clone());
        cx.spawn(async move |_, cx| {
            let started = handler::start_session(connection, &params).await;
            if let Some(events) = apply_start(&state, start, params, started, cx) {
                prompt.update(cx, |prompt, cx| prompt.set_text("", cx)).ok();
                show_events(&state, events, cx).await;
            }
        })
        .detach();
    }

    /// Says that the runner is slow if it has not answered `start` after [`SLOW_START_AFTER`].
    fn mark_slow_after_a_while(&self, start: StartId, cx: &mut Context<Self>) {
        let state = self.state.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SLOW_START_AFTER).await;
            state
                .update(cx, |state, cx| {
                    state.mark_slow(start);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    /// Opens the system dialog for folders and puts the chosen folder in the form. Shows the
    /// error when the dialog cannot open.
    fn choose_project_folder(
        &mut self,
        _: &ChooseProjectFolder,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        let (input, state) = (self.project_path.clone(), self.state.clone());
        cx.spawn(async move |_, cx| {
            let Ok(chosen) = chosen.await else {
                return;
            };
            cx.update(|cx| apply_chosen_folder(chosen, &input, &state, cx))
                .ok();
        })
        .detach();
    }

    /// Changes the shared state and redraws its views.
    fn update_state<R>(
        &self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut SessionsState) -> R,
    ) -> R {
        self.state.update(cx, |state, cx| {
            let changed = change(state);
            cx.notify();
            changed
        })
    }

    /// A click handler that dispatches `action` to this view.
    fn dispatch<A: Action>(
        &self,
        action: A,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<A> {
        let focus_handle = self.focus_handle.clone();
        move |_, window, cx| focus_handle.dispatch_action(&action, window, cx)
    }

    /// The project folder field: a text input and the button that opens the folder dialog.
    fn project_path_field(&self) -> impl IntoElement {
        Field::new()
            .child(FieldLabel::new().child("Project folder"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Input::new()
                            .id("project-path")
                            .state(&self.project_path)
                            .placeholder("/path/to/project")
                            .flex_1(),
                    )
                    .child(
                        Button::new()
                            .id("choose-project-folder")
                            .variant(ButtonVariant::Outline)
                            .icon_start(IconName::FolderOpen)
                            .on_click(self.dispatch(ChooseProjectFolder))
                            .child("Choose"),
                    ),
            )
    }

    /// The first message field.
    fn prompt_field(&self) -> impl IntoElement {
        Field::new()
            .child(FieldLabel::new().child("First message"))
            .child(
                Textarea::new()
                    .id("prompt")
                    .state(&self.prompt)
                    .placeholder("What should Claude Code do?")
                    .max_h(PROMPT_MAX_HEIGHT),
            )
    }

    /// The button that starts the session, with a spinner while the runner starts it.
    fn start_button(&self, is_starting: bool) -> impl IntoElement {
        let button = Button::new()
            .id("start-session")
            .disabled(is_starting)
            .on_click(self.dispatch(StartSession))
            .child("Start session");
        if is_starting {
            button.spinner_start(Spinner::new())
        } else {
            button.icon_start(IconName::SquareTerminal)
        }
    }
}

/// Ends `start` on `state` with the runner's answer, and hands back the events of the session it
/// started.
fn apply_start(
    state: &Entity<SessionsState>,
    start: StartId,
    params: SessionStartParams,
    started: Result<StartedSession, StartError>,
    cx: &mut AsyncApp,
) -> Option<SessionEvents> {
    let (result, events) = match started {
        Ok(started) => (Ok(started.result), Some(started.events)),
        Err(error) => (Err(error), None),
    };
    state
        .update(cx, |state, cx| {
            state.apply_start_result(start, params, result);
            cx.notify();
        })
        .ok()?;
    events
}

/// Adds each event of the session to `state` as it arrives, until its agent exits or the
/// connection closes.
async fn show_events(state: &Entity<SessionsState>, mut events: SessionEvents, cx: &mut AsyncApp) {
    while let Some(event) = events.next().await {
        let applied = state.update(cx, |state, cx| {
            state.apply_event(events.session_id(), event.kind);
            cx.notify();
        });
        if applied.is_err() {
            return;
        }
    }
    state
        .update(cx, |state, cx| {
            state.end_events(events.session_id());
            cx.notify();
        })
        .ok();
}

/// Puts the folder chosen in the dialog into `input`, or shows on `state` why it cannot. A
/// cancelled dialog changes nothing.
fn apply_chosen_folder(
    chosen: gpui::Result<Option<Vec<PathBuf>>>,
    input: &Entity<InputState>,
    state: &Entity<SessionsState>,
    cx: &mut App,
) {
    let folder = match chosen {
        Ok(paths) => paths.and_then(|paths| paths.into_iter().next()),
        Err(error) => {
            let message = format!("Cannot open the folder dialog: {error}. Type the path instead.");
            return show_error(state, message, cx);
        }
    };
    let Some(folder) = folder else { return };
    match folder_text(&folder) {
        Ok(text) => input.update(cx, |input, cx| input.set_text(text, cx)),
        Err(message) => show_error(state, message, cx),
    }
}

/// The path of `folder` as text. Fails for a path that is not valid UTF-8, because
/// `sessions/start` carries the path as a string and a lossy copy would name another folder.
fn folder_text(folder: &Path) -> Result<String, String> {
    folder.to_str().map(str::to_owned).ok_or_else(|| {
        format!(
            "Hexe cannot use {} because its path is not valid UTF-8.",
            folder.display()
        )
    })
}

/// Shows `message` on `state` and redraws its views.
fn show_error(state: &Entity<SessionsState>, message: String, cx: &mut App) {
    state.update(cx, |state, cx| {
        state.show_error(message);
        cx.notify();
    });
}

/// The notice that the runner has not answered the start yet, and why Start stays off.
fn slow_start_alert() -> impl IntoElement {
    Alert::new()
        .icon(Icon::new(IconName::Clock))
        .title(format!("Still waiting for {RUNNER_NAME}"))
        .description(format!(
            "{RUNNER_NAME} has not answered for {} seconds. The session shows in the sidebar once it starts. Start stays off until then, because a new start would wait behind this one and could start the same session twice.",
            SLOW_START_AFTER.as_secs()
        ))
}

/// The alert that says why the session did not start.
fn error_alert(error: SharedString) -> impl IntoElement {
    Alert::new()
        .variant(AlertVariant::Destructive)
        .icon(Icon::new(IconName::CircleAlert))
        .title("Cannot start the session")
        .description(error)
}

impl Render for NewSessionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let (is_starting, is_slow, error) =
            (state.is_starting(), state.is_slow(), state.error.clone());
        let theme = cx.theme();
        div()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::start_session))
            .on_action(cx.listener(Self::choose_project_folder))
            .id("new-session")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .p_8()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .w_full()
                    .max_w(FORM_WIDTH)
                    .child(
                        div()
                            .text_size(theme.text_lg)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Start a session"),
                    )
                    .child(
                        FieldGroup::new()
                            .child(self.project_path_field())
                            .child(self.prompt_field()),
                    )
                    .children(is_slow.then(slow_start_alert))
                    .children(error.map(error_alert))
                    .child(div().flex().child(self.start_button(is_starting))),
            )
    }
}

/// The list of started sessions in the sidebar. Clicking a session shows its output in the main
/// pane.
#[derive(Debug)]
pub struct SessionListView {
    state: Entity<SessionsState>,
    focus_handle: FocusHandle,
}

impl SessionListView {
    /// The list of the sessions in `state`, redrawn when it changes.
    pub fn new(state: Entity<SessionsState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Shows the output of the session in the main pane.
    fn show_session(&mut self, action: &ShowSession, _: &mut Window, cx: &mut Context<Self>) {
        let id = action.session_id.clone();
        self.state.update(cx, |state, cx| {
            state.select(Some(id));
            cx.notify();
        });
    }

    /// Shows the new-session form in the main pane.
    fn show_new_session_form(
        &mut self,
        _: &ShowNewSessionForm,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.update(cx, |state, cx| {
            state.select(None);
            cx.notify();
        });
    }

    /// A click handler that dispatches `action` to this view.
    fn dispatch<A: Action>(
        &self,
        action: A,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<A> {
        let focus_handle = self.focus_handle.clone();
        move |_, window, cx| focus_handle.dispatch_action(&action, window, cx)
    }

    /// The sidebar item of a session: the project name, with the first message below it. It is
    /// marked while the main pane shows the session.
    fn session_item(&self, session: &SessionSummary, is_selected: bool, cx: &App) -> AnyElement {
        let show = ShowSession {
            session_id: session.id.clone(),
        };
        session_item(session, cx)
            .is_active(is_selected)
            .on_click(self.dispatch(show))
            .into_any_element()
    }

    /// The button that shows the new-session form.
    fn new_session_button(&self) -> impl IntoElement {
        SidebarGroupAction::new()
            .id("show-new-session-form")
            .on_click(self.dispatch(ShowNewSessionForm))
            .child(Icon::new(IconName::Plus))
    }
}

/// The sidebar button of a session: the project name, with the first message below it.
fn session_item(session: &SessionSummary, cx: &App) -> SidebarMenuButton {
    SidebarMenuButton::new()
        .id(SharedString::from(format!("session-{}", session.id)))
        .size(SidebarMenuButtonSize::Large)
        .child(Icon::new(IconName::SquareTerminal))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(div().truncate().child(session.project_name().to_owned()))
                .child(
                    div()
                        .truncate()
                        .text_size(cx.theme().text_xs)
                        .text_color(cx.theme().muted_foreground)
                        .child(first_line(&session.prompt)),
                ),
        )
}

/// The first line of `text` that is not blank, trimmed.
fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned()
}

impl Render for SessionListView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let sessions = &state.sessions;
        let items: Vec<_> = sessions
            .iter()
            .map(|session| {
                let is_selected = state.selected.as_ref() == Some(&session.id);
                SidebarMenuItem::new().child(self.session_item(session, is_selected, cx))
            })
            .collect();
        let empty = sessions.is_empty().then(|| {
            div()
                .px_2()
                .text_size(cx.theme().text_sm)
                .text_color(cx.theme().muted_foreground)
                .child("No sessions yet")
        });
        div()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::show_session))
            .on_action(cx.listener(Self::show_new_session_form))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                SidebarContent::new().child(
                    SidebarGroup::new()
                        .action(self.new_session_button())
                        .child(SidebarGroupLabel::new().child("Sessions"))
                        .child(SidebarMenu::new().children(items))
                        .children(empty),
                ),
            )
    }
}

/// The main pane of Hexe Code: the output of the selected session, or the new-session form when
/// no session is selected.
#[derive(Debug)]
pub struct SessionsPaneView {
    state: Entity<SessionsState>,
    form: Entity<NewSessionView>,
    output: Entity<SessionOutputView>,
}

impl SessionsPaneView {
    /// The pane that switches between `form` and `output` when the selection in `state` changes.
    pub fn new(
        state: Entity<SessionsState>,
        form: Entity<NewSessionView>,
        output: Entity<SessionOutputView>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            form,
            output,
        }
    }
}

impl Render for SessionsPaneView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.state.read(cx).selected_session().is_some() {
            self.output.clone().into_any_element()
        } else {
            self.form.clone().into_any_element()
        }
    }
}

/// The live output of the selected session, and how it ended.
#[derive(Debug)]
pub struct SessionOutputView {
    state: Entity<SessionsState>,
    scrollers: HashMap<String, Entity<MessageScrollerState>>,
}

impl SessionOutputView {
    /// The output of the session selected in `state`, redrawn when it changes.
    pub fn new(state: Entity<SessionsState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            scrollers: HashMap::new(),
        }
    }

    /// The scroll state of the output of the session `id`, created on first use. It follows new
    /// output while the reader is at the bottom.
    fn scroller(&mut self, id: &str, cx: &mut Context<Self>) -> Entity<MessageScrollerState> {
        self.scrollers
            .entry(id.to_owned())
            .or_insert_with(|| cx.new(|_| MessageScrollerState::new().auto_scroll(true)))
            .clone()
    }
}

impl Render for SessionOutputView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(id) = self.state.read(cx).selected.clone() else {
            return div().into_any_element();
        };
        let scroller = self.scroller(&id, cx);
        let Some(session) = self.state.read(cx).selected_session() else {
            return div().into_any_element();
        };
        let rows: Vec<_> = session
            .output
            .iter()
            .map(|entry| MessageScrollerItem::new().child(output_row(entry, cx)))
            .chain(end_alert(session.status).map(|alert| MessageScrollerItem::new().child(alert)))
            .collect();
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(session_header(session, cx))
            .child(
                div().flex_1().min_h_0().child(
                    MessageScroller::new()
                        .state(&scroller)
                        .child(MessageScrollerContent::new().p_6().gap_3().children(rows))
                        .child(MessageScrollerButton::new()),
                ),
            )
            .into_any_element()
    }
}

/// The header of a session's output: the project name and the first message, and whether the
/// session still runs.
fn session_header(session: &SessionSummary, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_3()
        .px_6()
        .py_3()
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(session.project_name().to_owned()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(theme.text_xs)
                        .text_color(theme.muted_foreground)
                        .child(first_line(&session.prompt)),
                ),
        )
        .child(status_badge(session.status))
}

/// The badge that says whether the session still runs.
fn status_badge(status: SessionStatus) -> Badge {
    match status {
        SessionStatus::Running => Badge::new()
            .variant(BadgeVariant::Secondary)
            .spinner_start(Spinner::new())
            .child("Running"),
        SessionStatus::Disconnected => Badge::new()
            .variant(BadgeVariant::Outline)
            .child("Connection lost"),
        SessionStatus::Exited(_) => Badge::new().variant(BadgeVariant::Outline).child("Ended"),
    }
}

/// One entry of a session's output. Subagent entries are indented below the main agent's.
fn output_row(entry: &OutputEntry, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let row = div().text_size(theme.text_sm).child(entry.text.clone());
    let row = match entry.kind {
        OutputKind::Message => row,
        OutputKind::ToolCall => row
            .font_family(theme.font_mono.clone())
            .text_color(theme.muted_foreground),
        OutputKind::Notice => row.text_color(theme.muted_foreground),
        OutputKind::Error => row.text_color(theme.destructive),
    };
    if entry.from_subagent {
        row.ml_4().pl_3().border_l_2().border_color(theme.border)
    } else {
        row
    }
}

/// The alert at the end of the output that says how the session ended, or `None` while it runs.
fn end_alert(status: SessionStatus) -> Option<Alert> {
    let text = end_text(status)?;
    let alert = Alert::new().title(text);
    Some(match status {
        SessionStatus::Exited(Some(0)) => alert.icon(Icon::new(IconName::CircleCheck)),
        _ => alert
            .variant(AlertVariant::Destructive)
            .icon(Icon::new(IconName::CircleX)),
    })
}

/// How the session ended, in words, or `None` while it runs.
fn end_text(status: SessionStatus) -> Option<String> {
    match status {
        SessionStatus::Running => None,
        SessionStatus::Exited(Some(0)) => Some("The session ended.".to_owned()),
        SessionStatus::Exited(Some(code)) => {
            Some(format!("The session ended with exit code {code}."))
        }
        SessionStatus::Exited(None) => Some("The session was stopped by a signal.".to_owned()),
        SessionStatus::Disconnected => Some(format!(
            "The connection to {RUNNER_NAME} closed, so Hexe cannot show the rest of this session."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_text_keeps_a_utf8_path_as_it_is() {
        assert_eq!(
            folder_text(Path::new("/projects/ hexe ")).unwrap(),
            "/projects/ hexe "
        );
    }

    #[test]
    fn folder_text_rejects_a_path_that_is_not_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let folder = Path::new(std::ffi::OsStr::from_bytes(b"/projects/caf\xe9"));

        assert!(folder_text(folder).is_err());
    }

    #[test]
    fn end_text_names_a_failed_exit_code() {
        assert_eq!(
            end_text(SessionStatus::Exited(Some(2))).unwrap(),
            "The session ended with exit code 2."
        );
    }

    #[test]
    fn end_text_is_none_while_the_session_runs() {
        assert_eq!(end_text(SessionStatus::Running), None);
    }

    #[test]
    fn first_line_skips_blank_lines_and_trims() {
        assert_eq!(
            first_line("\n   \n    Fix the build  \nthen test"),
            "Fix the build"
        );
    }
}
