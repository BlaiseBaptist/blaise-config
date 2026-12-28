//! Calendar that drops down from the waybar clock. Running it again closes it.

use std::cell::Cell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use gtk::prelude::*;
use gtk::{gdk, glib};

const TOUCHPAD_STEP: f64 = 60.0;

const CSS: &str = "
window { background: transparent; }
.popup {
    background: #1b2636;
    color: #ffffff;
    border: 1px solid #3b4654;
    border-radius: 8px;
    padding: 8px;
}
calendar { background: transparent; color: #ffffff; border: none; font-size: 15px; }
calendar > header { border: none; }
calendar > header button { min-width: 32px; min-height: 32px; color: #ffffff; }
calendar > header > stack.month { min-width: 100px; }
calendar > grid > label { min-width: 30px; min-height: 28px; }
calendar > grid > label.today { font-weight: bold; box-shadow: inset 0 -3px #57cc99; }
calendar > grid > label.day-number:selected { background: #22577a; color: #ffffff; }
";

fn main() -> glib::ExitCode {
    // One small static window: the software renderer starts faster than GL.
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }
    let app = gtk::Application::builder()
        .application_id("io.github.blaisebaptist.CalendarPopup")
        .build();
    // A second launch activates the first instance, so this is the toggle.
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.close(),
        None => open(app),
    });
    app.run()
}

fn open(app: &gtk::Application) {
    let css = gtk::CssProvider::new();
    css.load_from_data(CSS);
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().expect("no display"),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_USER,
    );

    let calendar = gtk::Calendar::new();
    let today = gtk::Button::with_label("Today");
    today.connect_clicked(glib::clone!(
        #[weak]
        calendar,
        move |_| go_to_today(&calendar)
    ));

    let popup = gtk::Box::new(gtk::Orientation::Vertical, 6);
    popup.add_css_class("popup");
    popup.set_halign(gtk::Align::End);
    popup.set_valign(gtk::Align::Start);
    popup.set_margin_top(4);
    popup.set_margin_end(4);
    popup.append(&calendar);
    popup.append(&today);

    // The surface fills the output below the bar, invisible around the popup,
    // so that a click anywhere outside the popup can close it.
    let window = gtk::ApplicationWindow::new(app);
    window.init_layer_shell();
    window.set_namespace(Some("calendar-popup"));
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        window.set_anchor(edge, true);
    }
    window.set_child(Some(&popup));

    let click = gtk::GestureClick::builder().button(0).build();
    click.connect_pressed(glib::clone!(
        #[weak]
        window,
        #[weak]
        popup,
        move |_, _, x, y| {
            let inside = popup
                .compute_bounds(&window)
                .is_some_and(|b| b.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)));
            if !inside {
                window.close();
            }
        }
    ));
    window.add_controller(click);

    // One month per wheel notch, or per TOUCHPAD_STEP pixels of a swipe.
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
    let scrolled = Rc::new(Cell::new(0.0));
    scroll.connect_scroll_begin(glib::clone!(
        #[strong]
        scrolled,
        move |_| scrolled.set(0.0)
    ));
    scroll.connect_scroll(glib::clone!(
        #[weak]
        calendar,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |scroll, _, dy| {
            let step = match scroll.unit() {
                gdk::ScrollUnit::Surface => TOUCHPAD_STEP,
                _ => 1.0,
            };
            let total = scrolled.get() + dy;
            if total.abs() >= step {
                shift_months(&calendar, total.signum() as i32);
                scrolled.set(0.0);
            } else {
                scrolled.set(total);
            }
            glib::Propagation::Stop
        }
    ));
    popup.add_controller(scroll);

    // Capture, so the calendar's own arrow-key handling doesn't take these.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        window,
        #[weak]
        calendar,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, _| {
            match key {
                gdk::Key::Escape | gdk::Key::q => window.close(),
                gdk::Key::Left | gdk::Key::h => shift_months(&calendar, -1),
                gdk::Key::Right | gdk::Key::l => shift_months(&calendar, 1),
                gdk::Key::Up | gdk::Key::k => shift_months(&calendar, -12),
                gdk::Key::Down | gdk::Key::j => shift_months(&calendar, 12),
                gdk::Key::Home | gdk::Key::t => go_to_today(&calendar),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        }
    ));
    window.add_controller(keys);

    window.present();
}

fn shift_months(calendar: &gtk::Calendar, months: i32) {
    if let Ok(date) = calendar.date().add_months(months) {
        calendar.select_day(&date);
    }
}

fn go_to_today(calendar: &gtk::Calendar) {
    if let Ok(now) = glib::DateTime::now_local() {
        calendar.select_day(&now);
    }
}
