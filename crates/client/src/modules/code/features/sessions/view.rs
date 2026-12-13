//! The new-session form in the main pane and the session list in the sidebar.

use std::path::{Path, PathBuf};

use gpui::{
    Action, App, ClickEvent, Context, Entity, FocusHandle, FontWeight, IntoElement,
    PathPromptOptions, Pixels, Render, SharedString, Window, div, prelude::*, px,
};
use hexe_shared::RUNNER_NAME;
use hexe_shared::protocol::sessions::SessionStartParams;
use rustcn::prelude::*;

use super::actions::{ChooseProjectFolder, StartSession};
use super::handler;
use super::state::{SLOW_START_AFTER, SessionSummary, SessionsState, StartId};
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
    /// answers, however long that takes.
    fn start_in_background(
        &self,
        start: StartId,
        params: SessionStartParams,
        cx: &mut Context<Self>,
    ) {
        let connection = self.runner.read(cx).connection().cloned();
        let state = self.state.clone();
        cx.spawn(async move |_, cx| {
            let result = handler::start_session(connection, &params).await;
            state
                .update(cx, |state, cx| {
                    state.apply_start_result(start, params, result);
                    cx.notify();
                })
                .ok();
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

/// The list of started sessions in the sidebar.
#[derive(Debug)]
pub struct SessionListView {
    state: Entity<SessionsState>,
}

impl SessionListView {
    /// The list of the sessions in `state`, redrawn when it changes.
    pub fn new(state: Entity<SessionsState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

/// The sidebar item of a session: the project name, with the first message below it.
fn session_item(session: &SessionSummary, cx: &App) -> impl IntoElement {
    SidebarMenuItem::new().child(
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
        let sessions = &self.state.read(cx).sessions;
        let items: Vec<_> = sessions
            .iter()
            .map(|session| session_item(session, cx))
            .collect();
        let empty = sessions.is_empty().then(|| {
            div()
                .px_2()
                .text_size(cx.theme().text_sm)
                .text_color(cx.theme().muted_foreground)
                .child("No sessions yet")
        });
        SidebarContent::new().child(
            SidebarGroup::new()
                .child(SidebarGroupLabel::new().child("Sessions"))
                .child(SidebarMenu::new().children(items))
                .children(empty),
        )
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
    fn first_line_skips_blank_lines_and_trims() {
        assert_eq!(
            first_line("\n   \n    Fix the build  \nthen test"),
            "Fix the build"
        );
    }
}
