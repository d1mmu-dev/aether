//! A sideways row of cards (upstream `components/ui/HorizontalCarousel.tsx` with `CarouselItem`).
//!
//! The row scrolls natively (wheel, trackpad, finger, keyboard on a focused card) and snaps each card to its start.
//! From a laptop up (`lg`, upstream's `!isMobile && !isTablet`), a round arrow on each side scrolls by four fifths of
//! the visible width, and a dark fade marks the side that has more; both show only while there is more that way,
//! and the arrows fade in on hover or keyboard focus. Where the row stands is read from its scroll events, and from
//! the element itself when it is first sized and when the pointer enters (content can arrive after the first paint).

use vertigo::{DomElement, DomNode, JsJson, JsJsonNumber, ScrollEvent, Value, bind, dom};

use crate::i18n::Msg;
use crate::icons::icon;
use crate::prefs::Prefs;

/// Which ways the row can still scroll (upstream `canScrollLeft` / `canScrollRight`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
}

impl Edges {
    /// Upstream `checkScroll`: more to the left once scrolled at all, more to the right until within a pixel of the
    /// end (zoomed pages report fractional positions).
    pub fn of(scroll_left: f64, scroll_width: f64, client_width: f64) -> Edges {
        Edges {
            left: scroll_left > 0.0,
            right: scroll_left < scroll_width - client_width - 1.0,
        }
    }
}

/// How far an arrow scrolls (upstream `el.clientWidth * 0.8`).
pub fn scroll_step(client_width: f64) -> f64 {
    client_width * 0.8
}

/// Upstream `CarouselItem`: a card cell that keeps its width and snaps to its start; a phone shows a narrower card
/// so the next one peeks in.
pub fn carousel_item(content: DomNode) -> DomNode {
    dom! { <div class="flex-shrink-0 snap-start w-[140px] sm:w-[160px] md:w-(--card-w)">{content}</div> }
}

const ARROW: &str = "absolute top-1/2 -translate-y-1/2 z-(--z-raised) w-10 h-10 rounded-full bg-black/80 hidden lg:flex items-center justify-center opacity-0 group-hover/carousel:opacity-100 focus-visible:opacity-100 touch-reveal hover:bg-black hover:scale-105 transition-all border border-white/10";

/// The row around `items` (already wrapped in [`carousel_item`] or sized by the caller).
pub fn carousel(prefs: &Prefs, items: Vec<DomNode>) -> DomNode {
    carousel_with(prefs, Value::new(Edges::default()), items)
}

/// Mobile pages are full width; desktop retains the ordinary card arrows.
pub fn paged_carousel(prefs: &Prefs, items: Vec<DomNode>) -> DomNode {
    let pages = items.len();
    row(prefs, Value::new(Edges::default()), items, pages)
}

fn extent(track: &vertigo::DomElementRef) -> Option<f64> {
    let number = |name| match track.dom_access().get(name).fetch() {
        JsJson::Number(JsJsonNumber(n)) => Some(n),
        _ => None,
    };
    Some(number("scrollWidth")? - number("clientWidth")?)
}

fn read_edges(scroller: &vertigo::DomElementRef) -> Option<Edges> {
    let number = |name: &str| match scroller.dom_access().get(name).fetch() {
        JsJson::Number(JsJsonNumber(n)) => Some(n),
        _ => None,
    };
    Some(Edges::of(
        number("scrollLeft")?,
        number("scrollWidth")?,
        number("clientWidth")?,
    ))
}

/// [`carousel`] over a given edge state, so the arrows and fades can be checked without a browser.
fn carousel_with(prefs: &Prefs, edges: Value<Edges>, items: Vec<DomNode>) -> DomNode {
    row(prefs, edges, items, 0)
}

fn row(prefs: &Prefs, edges: Value<Edges>, items: Vec<DomNode>, pages: usize) -> DomNode {
    let current = Value::new(0usize);
    let update = bind!(current, |left: f64, range: f64| {
        if pages > 1 && range > 0.0 {
            current.set(
                (left / range * (pages - 1) as f64)
                    .round()
                    .clamp(0.0, (pages - 1) as f64) as usize,
            );
        }
    });
    let scroller = DomElement::new("div")
        .attr("class", "flex overflow-x-auto scrollbar-hide scroll-smooth snap-x snap-mandatory gap-(--card-gap) px-1 -mx-1 scroll-px-1")
        .attr("data-carousel-track", "true");
    let track = scroller.get_ref();
    let scroller = scroller
        .on_scroll(bind!(edges, update, |e: ScrollEvent| {
            update(e.scroll_left, e.scroll_width - e.client_width);
            let next = Edges::of(e.scroll_left, e.scroll_width, e.client_width);
            if vertigo::transaction(|c| edges.get(c)) != next {
                edges.set(next);
            }
        }))
        .on_resize(bind!(edges, track, update, |_| {
            measure(&track, &edges);
            if pages > 1
                && let Some(range) = extent(&track)
                && let JsJson::Number(JsJsonNumber(x)) =
                    track.dom_access().get("scrollLeft").fetch()
            {
                update(x, range);
            }
        }))
        .children(items);

    let by = |sign: f64| {
        let track = track.clone();
        move |_| {
            if !vertigo::get_driver().is_browser() {
                return;
            }
            if let JsJson::Number(JsJsonNumber(width)) =
                track.dom_access().get("clientWidth").fetch()
            {
                track
                    .dom_access()
                    .call(
                        "scrollBy",
                        vec![
                            JsJson::Number(JsJsonNumber(sign * scroll_step(width))),
                            JsJson::Number(JsJsonNumber(0.0)),
                        ],
                    )
                    .exec();
            }
        }
    };
    let (back, forward) = (by(-1.0), by(1.0));
    let left_label = prefs.text(Msg::ScrollLeft);
    let right_label = prefs.text(Msg::ScrollRight);
    let left = edges.render_value(move |e| {
        if !e.left {
            return dom! { <span class="hidden" /> };
        }
        let arrow = format!("{ARROW} left-0 -translate-x-1/2");
        dom! {
            <span>
                <button type="button" class={arrow} aria-label={left_label.clone()} on_click={back.clone()} data-carousel-arrow="left">
                    {icon("chevron-left", "w-5 h-5 text-white")}
                </button>
                <div aria-hidden="true" class="absolute left-0 top-0 bottom-0 w-8 bg-gradient-to-r from-black/50 to-transparent pointer-events-none hidden lg:block" data-carousel-fade="left"></div>
            </span>
        }
    });
    let right = edges.render_value(move |e| {
        if !e.right {
            return dom! { <span class="hidden" /> };
        }
        let arrow = format!("{ARROW} right-0 translate-x-1/2");
        dom! {
            <span>
                <button type="button" class={arrow} aria-label={right_label.clone()} on_click={forward.clone()} data-carousel-arrow="right">
                    {icon("chevron-right", "w-5 h-5 text-white")}
                </button>
                <div aria-hidden="true" class="absolute right-0 top-0 bottom-0 w-8 bg-gradient-to-l from-black/50 to-transparent pointer-events-none hidden lg:block" data-carousel-fade="right"></div>
            </span>
        }
    });
    let dots = if pages > 1 {
        let buttons = (0..pages).map(|i| {
            let go = bind!(track, |_| {
                if let Some(range) = extent(&track) {
                    track.dom_access().call("scrollTo",vec![(range * i as f64 / (pages-1) as f64).into(),0.into()]).exec();
                }
            });
            let label = prefs.text(Msg::GoToPage).map(move |prefix| format!("{prefix} {}",i+1));
            let active = current.map(move |n| (if n == i { "page" } else { "false" }).to_owned());
            dom! { <button type="button" class="group flex h-8 w-8 items-center justify-center" data-radio-dot={(i+1).to_string()} aria-label={label} aria-current={active} on_click={go}>
                <span class="h-2 w-2 rounded-full bg-[var(--text-muted)] group-aria-[current=page]:bg-brand"></span>
            </button> }
        }).collect::<Vec<_>>();
        Some(dom! { <div class="flex justify-center lg:hidden">{..buttons}</div> })
    } else {
        None
    };
    let enter = bind!(edges, track, || measure(&track, &edges));
    dom! {
        <div class="relative group/carousel" on_mouse_enter={enter}>
            {scroller}
            {left}
            {right}
            {..dots.into_iter().collect::<Vec<_>>()}
        </div>
    }
}

/// Reads where the row stands from the element (first sizing, pointer entering); outside a browser nothing.
fn measure(track: &vertigo::DomElementRef, edges: &Value<Edges>) {
    if !vertigo::get_driver().is_browser() {
        return;
    }
    if let Some(next) = read_edges(track)
        && vertigo::transaction(|c| edges.get(c)) != next
    {
        edges.set(next);
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use crate::auth::MemoryStorage;
    use vertigo::dev::inspect::{DomDebugFragment, log_start};

    fn prefs() -> Prefs {
        Prefs::new(Rc::new(MemoryStorage::default()), None)
    }

    fn draw(view: impl FnOnce() -> DomNode) -> DomDebugFragment {
        log_start();
        let node = view();
        let fragment = DomDebugFragment::from_log();
        drop(node);
        fragment
    }

    fn count(f: &DomDebugFragment, attr: &'static str, value: &str) -> usize {
        f.map
            .values()
            .filter(|n| n.attrs.get(&attr.into()).is_some_and(|v| v == value))
            .count()
    }

    #[test]
    fn edges_follow_upstream_check_scroll() {
        // At the start of a row wider than its view: only right.
        assert_eq!(
            Edges::of(0.0, 1000.0, 400.0),
            Edges {
                left: false,
                right: true
            }
        );
        // In the middle: both.
        assert_eq!(
            Edges::of(300.0, 1000.0, 400.0),
            Edges {
                left: true,
                right: true
            }
        );
        // Within a pixel of the end (fractional on a zoomed page): only left.
        assert_eq!(
            Edges::of(599.5, 1000.0, 400.0),
            Edges {
                left: true,
                right: false
            }
        );
        // Everything fits: neither.
        assert_eq!(Edges::of(0.0, 400.0, 400.0), Edges::default());
    }

    #[test]
    fn an_arrow_scrolls_four_fifths_of_the_view() {
        assert_eq!(scroll_step(1000.0), 800.0);
        assert_eq!(scroll_step(0.0), 0.0);
    }

    #[test]
    fn arrows_and_fades_show_only_toward_more() {
        let p = prefs();
        let edges = Value::new(Edges::default());
        let cards = || vec![carousel_item(dom! { <p>"a"</p> })];
        let f = draw(|| carousel_with(&p, edges.clone(), cards()));
        assert_eq!(count(&f, "data-carousel-track", "true"), 1);
        assert_eq!(count(&f, "data-carousel-arrow", "left"), 0);
        assert_eq!(count(&f, "data-carousel-arrow", "right"), 0);

        let f = draw(|| {
            carousel_with(
                &p,
                Value::new(Edges {
                    left: false,
                    right: true,
                }),
                cards(),
            )
        });
        assert_eq!(count(&f, "data-carousel-arrow", "left"), 0);
        assert_eq!(count(&f, "data-carousel-arrow", "right"), 1);
        assert_eq!(count(&f, "data-carousel-fade", "right"), 1);
        assert_eq!(count(&f, "aria-label", "Scroll right"), 1);

        let f = draw(|| {
            carousel_with(
                &p,
                Value::new(Edges {
                    left: true,
                    right: false,
                }),
                cards(),
            )
        });
        assert_eq!(count(&f, "data-carousel-arrow", "left"), 1);
        assert_eq!(count(&f, "data-carousel-fade", "left"), 1);
        assert_eq!(count(&f, "aria-label", "Scroll left"), 1);
        assert_eq!(count(&f, "data-carousel-arrow", "right"), 0);
    }
}
