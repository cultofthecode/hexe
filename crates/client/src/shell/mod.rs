//! The window, the module rail, the active module, the layout and the global keybindings. The
//! shell knows modules only through [`Module`] and holds no feature logic.

mod runner_status;

use std::fmt::Debug;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FontWeight, IntoElement, KeyBinding, Pixels, Render,
    SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use hexe_shared::APP_NAME;
use rustcn::prelude::*;

use tokio::signal::unix::{SignalKind, signal};

use crate::rpc::{Endpoint, Runtime};

gpui::actions!(shell, [Quit]);

/// The width of the module rail.
const RAIL_WIDTH: Pixels = px(48.);

/// The height of the header above the main pane and of the status bar.
const HEADER_HEIGHT: Pixels = px(48.);

/// What the shell needs from a module: its place on the rail, its sidebar and its main pane.
/// Each module's root implements it.
pub trait Module: Debug {
    /// The name shown on the rail and above the main pane.
    fn name(&self) -> SharedString;

    /// The icon of the module on the rail.
    fn icon(&self) -> IconName;

    /// The content of the module's sidebar.
    fn sidebar(&self, window: &mut Window, cx: &mut App) -> AnyElement;

    /// The content of the module's main pane.
    fn main_pane(&self, window: &mut Window, cx: &mut App) -> AnyElement;
}

/// Opens the app window with `modules` on the rail and the status of `runner`. Closing the
/// window, cmd-q / ctrl-q and SIGINT, SIGTERM or SIGHUP quit the app.
pub fn open_window(modules: Vec<Box<dyn Module>>, runner: Entity<Endpoint>, cx: &mut App) {
    bind_keys(cx);
    quit_on_termination_signal(cx);
    cx.open_window(window_options(cx), |_, cx| {
        cx.new(|cx| Shell::new(modules, runner, cx))
    })
    .expect("cannot open the window");
    cx.on_window_closed(|cx| cx.quit()).detach();
}

/// Binds the global shortcuts; `secondary` is cmd on macOS and ctrl on Linux.
fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("secondary-q", Quit, None)]);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

/// Quits the app when the process gets SIGINT, SIGTERM or SIGHUP, so the quit hooks run, for
/// example when the user presses Ctrl-C in the terminal that runs the app.
fn quit_on_termination_signal(cx: &mut App) {
    let signalled = cx.global::<Runtime>().spawn(termination_signal());
    cx.spawn(async move |cx| {
        if let Ok(Ok(())) = signalled.await {
            cx.update(|cx| cx.quit()).ok();
        }
    })
    .detach();
}

/// Resolves when the process gets SIGINT, SIGTERM or SIGHUP. Runs on the [`Runtime`].
async fn termination_signal() -> std::io::Result<()> {
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    tokio::select! {
        _ = interrupt.recv() => {}
        _ = terminate.recv() => {}
        _ = hangup.recv() => {}
    }
    Ok(())
}

/// A window centered on the screen, titled with the app name.
fn window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The root view: the module rail, the active module and the status bar.
#[derive(Debug)]
struct Shell {
    modules: Vec<Box<dyn Module>>,
    active: usize,
    sidebar_open: bool,
    runner: Entity<Endpoint>,
}

impl Shell {
    /// Shows the first module and redraws whenever the runner's status changes.
    fn new(
        modules: Vec<Box<dyn Module>>,
        runner: Entity<Endpoint>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&runner, |_, _, cx| cx.notify()).detach();
        Self {
            modules,
            active: 0,
            sidebar_open: true,
            runner,
        }
    }

    /// Shows the module at `index`.
    fn activate(&mut self, index: usize, cx: &mut Context<Self>) {
        self.active = index;
        cx.notify();
    }

    /// Opens or collapses the sidebar of the active module.
    fn set_sidebar_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.sidebar_open = open;
        cx.notify();
    }

    /// The narrow column with one button per module.
    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons: Vec<_> = (0..self.modules.len())
            .map(|index| self.rail_button(index, cx))
            .collect();
        Sidebar::new()
            .collapsible(SidebarCollapsible::None)
            .width(RAIL_WIDTH)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .child(
                SidebarContent::new()
                    .child(SidebarGroup::new().child(SidebarMenu::new().children(buttons))),
            )
    }

    /// The rail button of the module at `index`, with its name in a tooltip.
    fn rail_button(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let module = &self.modules[index];
        let button = SidebarMenuButton::new()
            .id(("rail", index))
            .is_active(index == self.active)
            .on_click(cx.listener(move |shell, _, _, cx| shell.activate(index, cx)))
            .child(Icon::new(module.icon()));
        SidebarMenuItem::new()
            .child(
                Tooltip::new()
                    .id(("rail-tooltip", index))
                    .side(TooltipSide::Right)
                    .trigger(button)
                    .child(module.name()),
            )
            .into_any_element()
    }

    /// The active module: its sidebar, and its main pane below a header.
    fn active_module(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let module = &self.modules[self.active];
        let shell = cx.entity();
        SidebarProvider::new()
            .flex_1()
            .min_w_0()
            .open(self.sidebar_open)
            .on_open_change(move |open, _, cx| {
                shell.update(cx, |shell, cx| shell.set_sidebar_open(open, cx))
            })
            .sidebar(Sidebar::new().child(module.sidebar(window, cx)))
            .child(
                SidebarInset::new()
                    .child(module_header(module.name(), cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .child(module.main_pane(window, cx)),
                    ),
            )
    }

    /// The bar at the bottom of the window with the runner's status.
    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(HEADER_HEIGHT / 1.5)
            .px_3()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .text_size(theme.text_xs)
            .text_color(theme.muted_foreground)
            .child(runner_status::view(self.runner.read(cx)))
    }
}

/// The header above the main pane: the sidebar toggle and the module name.
fn module_header(name: SharedString, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .h(HEADER_HEIGHT)
        .px_4()
        .border_b_1()
        .border_color(theme.border)
        .child(SidebarTrigger::new())
        .child(
            Separator::new()
                .orientation(SeparatorOrientation::Vertical)
                .h_4(),
        )
        .child(
            div()
                .text_size(theme.text_base)
                .font_weight(FontWeight::MEDIUM)
                .child(name),
        )
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (background, foreground, font) =
            (theme.background, theme.foreground, theme.font_sans.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .text_color(foreground)
            .font_family(font)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.rail(cx))
                    .child(self.active_module(window, cx)),
            )
            .child(self.status_bar(cx))
    }
}
