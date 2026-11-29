//! Qué pestañas bajan de nivel (el `HibernationPolicy` de C#). Es pura: el que la llama aplica las acciones.
//!
//! Reglas, en orden:
//!   1. La pestaña activa nunca se suspende ni se descarta; con el foco perdido pasa a memoria baja.
//!   2. Las que reproducen audio (o están en reunión) no se tocan.
//!   3. Inactiva `discard_after_minutes` → descartar (si es keep-alive, sólo suspender); inactiva
//!      `suspend_after_seconds` (o foco perdido `focus_lost_seconds`) → suspender.
//!   4. Si la memoria supera el presupuesto, se descartan pestañas de fondo (`budget_victims`) hasta quedar en
//!      `BUDGET_TARGET` del tope. Después de un descarte por tope se espera `BUDGET_COOLDOWN`, salvo que la memoria
//!      siga subiendo por encima de la de ese momento.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};

use crate::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TabState {
    /// Visible o en memoria normal.
    Live,
    /// Memoria baja + scripts pausados; vuelve al instante.
    Suspended,
    /// WebView destruido; queda URL, título y scroll. Se recarga al activarla.
    Discarded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HibernateAction {
    LowerMemory,
    Suspend,
    Discard,
}

/// Foto de una pestaña para decidir.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabSnapshot {
    pub id: i32,
    pub is_active: bool,
    pub state: TabState,
    pub last_active_utc: DateTime<Utc>,
    pub playing_audio: bool,
    /// No se puede descartar (p. ej. tiene un formulario escrito sin enviar); sí suspender.
    pub keep_alive: bool,
    /// Modo reunión: la pestaña nunca baja de memoria, ni se duerme ni se descarta.
    pub in_meeting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyDecision {
    pub tab_id: i32,
    pub action: HibernateAction,
    pub reason: String,
}

impl PolicyDecision {
    pub fn new(tab_id: i32, action: HibernateAction, reason: &str) -> Self {
        PolicyDecision { tab_id, action, reason: reason.to_string() }
    }
}

/// Memoria medida: total del navegador y la parte que ocupan las páginas (renderers + GPU).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemoryReading {
    pub total_mb: f64,
    pub pages_mb: f64,
}

/// Último descarte por tope: cuándo y con cuánta memoria total.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BudgetDiscard {
    pub at_utc: DateTime<Utc>,
    pub total_mb: f64,
}

pub const BUDGET_COOLDOWN: Duration = Duration::seconds(15);

/// Al descartar por tope se apunta a este porcentaje del tope, para que la próxima página entre sin volver a pasarlo.
pub const BUDGET_TARGET: f64 = 0.85;

/// Lo mínimo que se reserva para una página que va a cargar, aunque las vivas ocupen menos.
pub const MIN_PAGE_MB: f64 = 100.0;

fn seconds(d: Duration) -> f64 {
    d.num_microseconds().map(|u| u as f64 / 1e6).unwrap_or(d.num_seconds() as f64)
}

pub fn decide(
    tabs: &[TabSnapshot],
    now_utc: DateTime<Utc>,
    settings: &Settings,
    focus_lost_since_utc: Option<DateTime<Utc>>,
    memory: Option<MemoryReading>,
    active_already_lowered: bool,
    last_budget_discard: Option<BudgetDiscard>,
) -> Vec<PolicyDecision> {
    let mut decisions = Vec::new();
    let focus_lost =
        focus_lost_since_utc.is_some_and(|since| seconds(now_utc - since) >= settings.focus_lost_seconds as f64);
    let mut discarded = HashSet::new();

    for t in tabs {
        if t.is_active {
            if focus_lost && !active_already_lowered && t.state == TabState::Live && !t.in_meeting {
                decisions.push(PolicyDecision::new(t.id, HibernateAction::LowerMemory, "focus_lost"));
            }
            continue;
        }
        if t.playing_audio || t.in_meeting || t.state == TabState::Discarded {
            continue;
        }
        let idle = seconds(now_utc - t.last_active_utc);
        if idle / 60.0 >= settings.discard_after_minutes as f64 && !t.keep_alive {
            decisions.push(PolicyDecision::new(t.id, HibernateAction::Discard, "idle"));
            discarded.insert(t.id);
        } else if t.state == TabState::Live && (focus_lost || idle >= settings.suspend_after_seconds as f64) {
            let reason = if focus_lost { "focus_lost" } else { "idle" };
            decisions.push(PolicyDecision::new(t.id, HibernateAction::Suspend, reason));
        }
    }

    let cooling_down = match (last_budget_discard, memory) {
        (Some(last), Some(now)) => now_utc - last.at_utc < BUDGET_COOLDOWN && now.total_mb <= last.total_mb,
        _ => false,
    };
    if let Some(m) = memory
        && m.total_mb > settings.ram_budget_mb as f64
        && !cooling_down
    {
        for id in budget_victims(tabs, now_utc, settings, m, 0.0, Some(&discarded)) {
            decisions.retain(|d| d.tab_id != id);
            decisions.push(PolicyDecision::new(id, HibernateAction::Discard, "budget"));
        }
    }
    decisions
}

/// Pestañas a descartar para que la memoria actual más `incoming_mb` (una página por cargar) quede en
/// `BUDGET_TARGET` del tope. Primero las de fondo usadas hace más tiempo; las recientes al final. Nunca la activa,
/// la que suena, las keep-alive ni las de `skip`. Cuántas: lo que sobra ÷ lo que ocupa en promedio cada viva.
pub fn budget_victims(
    tabs: &[TabSnapshot],
    now_utc: DateTime<Utc>,
    settings: &Settings,
    memory: MemoryReading,
    incoming_mb: f64,
    skip: Option<&HashSet<i32>>,
) -> Vec<i32> {
    let overflow = memory.total_mb + incoming_mb - settings.ram_budget_mb as f64 * BUDGET_TARGET;
    if overflow <= 0.0 {
        return Vec::new();
    }
    let gone = |t: &TabSnapshot| t.state == TabState::Discarded || skip.is_some_and(|s| s.contains(&t.id));
    let per_tab = average_live_tab_mb(tabs, memory, skip);
    let needed = if per_tab > 0.0 { (overflow / per_tab).ceil() as i64 } else { 1 };

    let mut recent: Vec<&TabSnapshot> = tabs
        .iter()
        .filter(|t| {
            !t.is_active
                && !gone(t)
                && seconds(now_utc - t.last_active_utc) / 60.0 < settings.budget_keep_recent_minutes as f64
        })
        .collect();
    recent.sort_by(|a, b| b.last_active_utc.cmp(&a.last_active_utc)); // estable, como OrderByDescending
    let recent: HashSet<i32> =
        recent.iter().take(settings.budget_keep_recent_tabs.max(0) as usize).map(|t| t.id).collect();

    let mut candidates: Vec<&TabSnapshot> = tabs
        .iter()
        .filter(|t| !t.is_active && !t.playing_audio && !t.in_meeting && !t.keep_alive && !gone(t))
        .collect();
    candidates.sort_by_key(|t| (recent.contains(&t.id), t.last_active_utc));
    candidates.iter().take(needed.max(1) as usize).map(|t| t.id).collect()
}

/// Lo que se espera que ocupe una página por cargar: el promedio de las vivas, como mínimo `MIN_PAGE_MB`.
pub fn estimate_page_mb(tabs: &[TabSnapshot], memory: MemoryReading) -> f64 {
    MIN_PAGE_MB.max(average_live_tab_mb(tabs, memory, None))
}

fn average_live_tab_mb(tabs: &[TabSnapshot], memory: MemoryReading, skip: Option<&HashSet<i32>>) -> f64 {
    let alive = tabs
        .iter()
        .filter(|t| t.state != TabState::Discarded && !skip.is_some_and(|s| s.contains(&t.id)))
        .count();
    if alive > 0 { memory.pages_mb / alive as f64 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 7, 12, 0, 0).unwrap()
    }

    fn s() -> Settings {
        let mut s = Settings::default();
        s.suspend_after_seconds = 60;
        s.discard_after_minutes = 15;
        s.focus_lost_seconds = 10;
        s.ram_budget_mb = 1000;
        s.budget_keep_recent_minutes = 3;
        s
    }

    #[derive(Default)]
    struct T {
        state: Option<TabState>,
        active: bool,
        audio: bool,
        keep: bool,
        meeting: bool,
    }

    fn tab(id: i32, idle: f64, o: T) -> TabSnapshot {
        TabSnapshot {
            id,
            is_active: o.active,
            state: o.state.unwrap_or(TabState::Live),
            last_active_utc: now() - Duration::microseconds((idle * 1e6) as i64),
            playing_audio: o.audio,
            keep_alive: o.keep,
            in_meeting: o.meeting,
        }
    }

    fn live(id: i32, idle: f64) -> TabSnapshot {
        tab(id, idle, T::default())
    }
    fn active(id: i32) -> TabSnapshot {
        tab(id, 0.0, T { active: true, ..Default::default() })
    }
    fn st(id: i32, idle: f64, state: TabState) -> TabSnapshot {
        tab(id, idle, T { state: Some(state), ..Default::default() })
    }
    fn ago(secs: i64) -> Option<DateTime<Utc>> {
        Some(now() - Duration::seconds(secs))
    }

    fn run(
        tabs: &[TabSnapshot],
        focus_lost: Option<DateTime<Utc>>,
        mem: Option<f64>,
        lowered: bool,
        pages: f64,
        last: Option<BudgetDiscard>,
    ) -> Vec<PolicyDecision> {
        decide(tabs, now(), &s(), focus_lost, mem.map(|m| MemoryReading { total_mb: m, pages_mb: pages }), lowered, last)
    }

    fn budget_ids(d: &[PolicyDecision]) -> Vec<i32> {
        let mut v: Vec<i32> = d.iter().filter(|x| x.reason == "budget").map(|x| x.tab_id).collect();
        v.sort();
        v
    }

    fn discards(d: Vec<PolicyDecision>) -> Vec<PolicyDecision> {
        d.into_iter().filter(|x| x.action == HibernateAction::Discard).collect()
    }

    #[test]
    fn meeting_tabs_are_never_lowered_slept_or_discarded() {
        let bg = [active(1), tab(2, 3600.0, T { meeting: true, ..Default::default() })];
        assert!(!run(&bg, ago(60), Some(5000.0), false, 3000.0, None).iter().any(|x| x.tab_id == 2));
        let act = [tab(1, 0.0, T { active: true, meeting: true, ..Default::default() }), live(2, 5.0)];
        assert!(!run(&act, ago(60), None, false, 0.0, None).iter().any(|x| x.tab_id == 1));
    }

    #[test]
    fn background_tab_sleeps_after_idle_threshold_not_before() {
        let d = run(&[active(1), live(2, 59.0), live(3, 60.0)], None, None, false, 0.0, None);
        assert_eq!(vec![PolicyDecision::new(3, HibernateAction::Suspend, "idle")], d);
    }

    #[test]
    fn long_idle_tab_is_discarded_even_if_suspended() {
        let tabs = [active(1), st(2, 900.0, TabState::Suspended), st(3, 900.0, TabState::Discarded)];
        assert_eq!(vec![PolicyDecision::new(2, HibernateAction::Discard, "idle")], run(&tabs, None, None, false, 0.0, None));
    }

    #[test]
    fn active_and_audio_tabs_are_never_put_to_sleep() {
        let tabs = [tab(1, 3600.0, T { active: true, ..Default::default() }), tab(2, 3600.0, T { audio: true, ..Default::default() })];
        assert!(run(&tabs, None, Some(5000.0), false, 0.0, None).is_empty());
    }

    #[test]
    fn focus_loss_waits_threshold_then_sleeps_background_and_lowers_active_once() {
        let tabs = [active(1), live(2, 5.0)];
        assert!(run(&tabs, ago(9), None, false, 0.0, None).is_empty());
        let d = run(&tabs, ago(10), None, false, 0.0, None);
        assert!(d.contains(&PolicyDecision::new(1, HibernateAction::LowerMemory, "focus_lost")));
        assert!(d.contains(&PolicyDecision::new(2, HibernateAction::Suspend, "focus_lost")));
        assert!(!run(&tabs, ago(30), None, true, 0.0, None).iter().any(|x| x.tab_id == 1));
    }

    #[test]
    fn over_budget_discards_least_recently_used_background_tab() {
        let tabs = [active(1), live(2, 300.0), st(3, 600.0, TabState::Suspended), live(4, 400.0)];
        let d = discards(run(&tabs, None, Some(1001.0), false, 0.0, None));
        assert_eq!(vec![PolicyDecision::new(3, HibernateAction::Discard, "budget")], d);
    }

    #[test]
    fn far_over_budget_discards_enough_tabs_at_once() {
        let tabs = [active(1), live(2, 840.0), live(3, 780.0), live(4, 720.0), live(5, 660.0)];
        assert_eq!(vec![2, 3, 4], budget_ids(&run(&tabs, None, Some(1450.0), false, 1000.0, None)));
    }

    #[test]
    fn budget_never_discards_keep_alive_tabs() {
        let tabs = [active(1), live(2, 60.0), tab(3, 600.0, T { keep: true, ..Default::default() })];
        let d = discards(run(&tabs, None, Some(5000.0), false, 3000.0, None));
        assert_eq!(vec![PolicyDecision::new(2, HibernateAction::Discard, "budget")], d);
    }

    #[test]
    fn recent_tabs_are_discarded_last() {
        let tabs = [active(1), st(2, 30.0, TabState::Suspended), st(3, 90.0, TabState::Suspended), live(4, 600.0)];
        assert_eq!(vec![4], budget_ids(&run(&tabs, None, Some(1100.0), false, 1200.0, None)));
        assert_eq!(vec![3, 4], budget_ids(&run(&tabs, None, Some(1400.0), false, 1200.0, None)));
    }

    #[test]
    fn burst_of_recent_tabs_discards_the_two_most_recent_last() {
        let tabs = [active(1), live(2, 50.0), live(3, 40.0), live(4, 30.0), live(5, 20.0), live(6, 10.0)];
        assert_eq!(vec![2, 3, 4], budget_ids(&run(&tabs, None, Some(2300.0), false, 3000.0, None)));
    }

    #[test]
    fn room_is_made_before_loading_a_page_that_would_pass_the_budget() {
        let tabs = [active(1), live(2, 600.0), live(3, 300.0), live(4, 900.0)];
        let mem = MemoryReading { total_mb: 800.0, pages_mb: 600.0 };
        let page = estimate_page_mb(&tabs, mem);
        assert_eq!(150.0, page);
        let skip: HashSet<i32> = [4].into();
        assert_eq!(vec![2], budget_victims(&tabs, now(), &s(), mem, page, Some(&skip)));
        let roomy = MemoryReading { total_mb: 500.0, pages_mb: 300.0 };
        assert!(budget_victims(&tabs, now(), &s(), roomy, page, Some(&skip)).is_empty());
    }

    #[test]
    fn keep_alive_tab_is_only_suspended_when_idle_for_long() {
        let tabs = [active(1), tab(2, 1200.0, T { keep: true, ..Default::default() })];
        assert_eq!(vec![PolicyDecision::new(2, HibernateAction::Suspend, "idle")], run(&tabs, None, None, false, 0.0, None));
    }

    #[test]
    fn budget_waits_cooldown_unless_memory_keeps_rising() {
        let tabs = [active(1), st(2, 600.0, TabState::Suspended)];
        let last = |secs: i64, mb: f64| Some(BudgetDiscard { at_utc: now() - Duration::seconds(secs), total_mb: mb });
        assert!(run(&tabs, None, Some(2000.0), false, 0.0, last(14, 2000.0)).is_empty());
        assert_eq!(1, run(&tabs, None, Some(2000.0), false, 0.0, last(15, 2000.0)).len());
        assert_eq!(1, run(&tabs, None, Some(2100.0), false, 0.0, last(5, 2000.0)).len());
    }

    #[test]
    fn budget_victim_skips_tabs_already_discarded_by_idle_rule() {
        let d = run(&[active(1), live(2, 1200.0), live(3, 300.0)], None, Some(2000.0), false, 0.0, None);
        assert!(d.contains(&PolicyDecision::new(2, HibernateAction::Discard, "idle")));
        assert!(d.contains(&PolicyDecision::new(3, HibernateAction::Discard, "budget")));
    }

    #[test]
    fn under_budget_does_nothing_extra() {
        assert!(run(&[active(1), live(2, 30.0)], None, Some(1000.0), false, 0.0, None).is_empty());
    }
}
