//! The window that asks which project to open, for a launch from an icon.

use roomkit_code::ProjectChoice;
use roomkit_gui::rune::{
    self, App, AppSpec, Color, Cx, El, FileDialogOptions, Image, ImageCache, ScrollSpec,
    SurfaceFit, TextStyle, Tx, col, color::srgb_decode, el, icon, row, text,
};
use roomkit_gui::rune_kit::{Button, ButtonVariant, ControlSize, Kit, PaletteFocus, PaletteSeed};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
};

const MARK: &[u8] = include_bytes!("../../src/updates/assets/roomkit-mark.svg");

// The conversation window's palette, which roomkit-gui keeps to itself.
const NAVY: u32 = 0x0f172a;
const SLATE: u32 = 0x1e293b;
const LINE: u32 = 0x334155;
const INK: u32 = 0xf1f5f9;
const MUTED: u32 = 0x94a3b8;
const INDIGO: u32 = 0x6366f1;
const ROSE: u32 = 0xfda4af;

type Chosen = Rc<RefCell<Option<PathBuf>>>;

struct State {
    recent: Vec<PathBuf>,
    chosen: Chosen,
    error: Option<String>,
    kit: Kit,
    mark: Option<(ImageCache, Image)>,
}

impl State {
    fn new(recent: Vec<PathBuf>, chosen: Chosen) -> Self {
        let mut kit = Kit::from_palette_focus(
            PaletteSeed {
                bg: swatch(NAVY),
                fg: swatch(INK),
                accent: swatch(INDIGO),
            },
            PaletteFocus::Custom(swatch(0x818cf8)),
        );
        kit.c.bg_icon_button_contrast = swatch(0x4f46e5);
        kit.c.submit_fg = Color::WHITE;
        Self {
            recent,
            chosen,
            error: None,
            kit,
            mark: None,
        }
    }

    fn open(&mut self, project: PathBuf, tx: &mut Tx) {
        if project.is_dir() {
            *self.chosen.borrow_mut() = Some(project);
            tx.quit();
        } else {
            self.error = Some(format!("{} is no longer there.", project.display()));
            self.recent.retain(|path| path.is_dir());
        }
    }

    fn browse(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Choose a project folder".into(),
            ..FileDialogOptions::default()
        };
        tx.open_folder(options, |s: &mut Self, result, tx| match result {
            Ok(Some(project)) => s.open(project, tx),
            Ok(None) => {}
            Err(error) => s.error = Some(format!("Could not open the folder picker: {error}")),
        });
    }
}

/// Ask for the project, then open it. Closing the window ends the launch.
pub fn choose(choice: ProjectChoice) -> ExitCode {
    let chosen = Chosen::default();
    let state = State::new(choice.recent().to_vec(), chosen.clone());
    roomkit_gui::set_app_id(crate::APP_ID);
    // The project opens from here, once the window has returned.
    rune::orderly_exit();
    let spec = AppSpec {
        setup: Some(|s: &mut State, wake| {
            let cache = ImageCache::new(wake);
            let mark = cache.svg(MARK, 40.0, 3.0);
            s.mark = Some((cache, mark));
        }),
        ..AppSpec::new("RoomKit Code", (560.0, 520.0), || unreachable!(), view)
    };
    let shown = App::new(spec)
        .color_scheme(rune::ColorScheme::Dark)
        .args([])
        .init(move || state)
        .try_run();
    if let Err(error) = shown {
        crate::alert(&error.to_string());
        return ExitCode::FAILURE;
    }
    let Some(project) = chosen.take() else {
        return ExitCode::SUCCESS;
    };
    match choice.open(&project) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            crate::alert(&format!("Could not open {}: {error}", project.display()));
            ExitCode::FAILURE
        }
    }
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let browse = Button::new("Choose a folder…")
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Large)
        .on_press(State::browse)
        .build(&s.kit)
        .key("browse");
    let browse = row().w_full().child(browse);
    let mut page = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(swatch(NAVY))
        .padding(28.0)
        // macOS draws the window's buttons over its content.
        .pt(if cfg!(target_os = "macos") {
            48.0
        } else {
            28.0
        })
        .gap(18.0)
        .child(heading(s));
    if let Some(error) = &s.error {
        page = page.child(
            text(error)
                .color(swatch(ROSE))
                .font(TextStyle::new(13.0, 450.0))
                .role("alert")
                .wrap_anywhere(),
        );
    }
    if s.recent.is_empty() {
        return page.child(browse);
    }
    let recent = s.recent.iter().map(|path| project_row(path, &s.kit));
    page.child(
        col()
            .key("recent")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(8.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .children(recent),
    )
    .child(browse)
}

fn heading(s: &State) -> El {
    let mut heading = row().w_full().min_w(0.0).gap(14.0).center_y();
    if let Some((_, mark)) = &s.mark {
        heading = heading.child(
            el().size(40.0, 40.0)
                .shrink_by(0.0)
                .pixels_fit(mark.pixels(), SurfaceFit::Fit)
                .a11y_hidden(),
        );
    }
    let explanation = "Code reads and changes files in the folder you open.";
    heading.child(
        col()
            .min_w(0.0)
            .grow(1.0)
            .gap(4.0)
            .child(
                text("Open a project")
                    .color(swatch(INK))
                    .font(TextStyle::new(20.0, 650.0)),
            )
            .child(muted(explanation).wrap()),
    )
}

fn project_row(path: &Path, k: &Kit) -> El {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let name = name.to_string_lossy().into_owned();
    let folder = path.display().to_string();
    let project = path.to_path_buf();
    k.interactive(
        row()
            .w_full()
            .min_w(0.0)
            .shrink_by(0.0)
            .center_y()
            .gap(10.0)
            .px(14.0)
            .py(10.0)
            .radius(8.0)
            .fill(swatch(SLATE))
            .border(1.0, swatch(LINE)),
    )
    .key(folder.clone())
    .role("button")
    .label(&name)
    .description(&folder)
    .focusable(true)
    .on_press(move |s: &mut State, tx: &mut Tx| s.open(project.clone(), tx))
    .child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(3.0)
            .child(
                text(name)
                    .color(swatch(INK))
                    .font(TextStyle::new(14.0, 600.0))
                    .truncate_fade(),
            )
            .child(muted(&from_home(path)).truncate_fade())
            .a11y_hidden(),
    )
    .child(
        icon(k.glyph.caret_right, 16.0)
            .color(swatch(MUTED))
            .a11y_hidden(),
    )
}

/// The path as a shell shortens it, to leave room for its end.
fn from_home(path: &Path) -> String {
    let short = std::env::home_dir().and_then(|home| {
        let below = path.strip_prefix(home).ok()?;
        Some(Path::new("~").join(below).display().to_string())
    });
    short.unwrap_or_else(|| path.display().to_string())
}

fn muted(value: &str) -> El {
    text(value)
        .color(swatch(MUTED))
        .font(TextStyle::new(12.5, 450.0))
}

fn swatch(rgb: u32) -> Color {
    let channel = |shift: u32| srgb_decode(((rgb >> shift) & 255) as f32 / 255.0);
    Color {
        r: channel(16),
        g: channel(8),
        b: channel(0),
        a: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn window(recent: Vec<PathBuf>) -> (Runtime<State>, Chosen) {
        let chosen = Chosen::default();
        let env = Env {
            system_dark: true,
            scale: 2.0,
        };
        let state = State::new(recent, chosen.clone());
        let mut rt = Runtime::new(state, view, (560.0, 520.0), env);
        rt.frame(0.0);
        (rt, chosen)
    }

    fn press(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).expect("the control is in the window");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn a_recent_project_opens_and_a_removed_one_says_so() {
        let folder = std::env::temp_dir();
        let removed = folder.join("roomkit-code-removed-project");
        let (mut rt, chosen) = window(vec![removed.clone(), folder.clone()]);
        press(&mut rt, &removed.display().to_string());
        assert!(chosen.borrow().is_none());
        assert!(rt.state.error.is_some());
        assert_eq!(rt.state.recent, std::slice::from_ref(&folder));
        rt.frame(1.0 / 60.0);
        press(&mut rt, &folder.display().to_string());
        assert_eq!(chosen.take(), Some(folder));
    }

    #[test]
    fn a_folder_is_chosen_with_the_system_picker_and_cancelling_stays() {
        let (mut rt, chosen) = window(Vec::new());
        press(&mut rt, "browse");
        rt.resolve_file_dialog(None).expect("the picker is open");
        rt.frame(1.0 / 60.0);
        assert!(chosen.borrow().is_none());
        press(&mut rt, "browse");
        rt.resolve_file_dialog(Some(std::env::temp_dir()))
            .expect("the picker is open");
        rt.frame(1.0 / 60.0);
        assert_eq!(chosen.take(), Some(std::env::temp_dir()));
    }
}
