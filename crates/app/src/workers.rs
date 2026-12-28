//! Background threads. The UI thread never generates stitches and never
//! talks to Affinity; it only exchanges messages with these workers, so the
//! window stays responsive no matter how heavy a design is.

use affinity_bridge::{Affinity, BridgeError, PollState, Snapshot};
use inkstitch_core::design::Design;
use inkstitch_core::plan::StitchPlan;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- engine

pub struct PlanResult {
    /// The design revision this plan was generated from.
    pub revision: u64,
    pub plan: StitchPlan,
    pub issues: Vec<(String, String)>,
    /// How each object is interpreted (for the inspector and the canvas overlay).
    pub reports: Vec<inkstitch_core::elements::explain::ObjectReport>,
    /// Object ids in stitching order (differs from the list when automatic order is on).
    pub order: Vec<String>,
    /// What automatic order achieved.
    pub order_summary: Option<String>,
    /// Notes about the design as a whole (basting).
    pub design_notes: Vec<String>,
    pub elapsed: Duration,
}

pub struct Engine {
    tx: Sender<(u64, Arc<Design>)>,
    pub rx: Receiver<PlanResult>,
}

impl Engine {
    pub fn spawn(ctx: egui::Context) -> Engine {
        let (tx, job_rx) = mpsc::channel::<(u64, Arc<Design>)>();
        let (result_tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("stitch-engine".into())
            .spawn(move || {
                while let Ok(mut job) = job_rx.recv() {
                    // Only the newest request matters: skip any that queued
                    // up while the previous one was being generated.
                    while let Ok(newer) = job_rx.try_recv() {
                        job = newer;
                    }
                    let (revision, design) = job;
                    let started = Instant::now();
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inkstitch_core::prepare::generate(&design)));
                    let (plan, issues, order, notes, order_summary, design_notes) = match outcome {
                        Ok((plan, issues, prepared)) => (
                            plan,
                            issues.into_iter().map(|i| (i.id, i.message)).collect(),
                            prepared.order().into_iter().filter_map(|i| design.objects.get(i).map(|o| o.id.clone())).collect(),
                            prepared.notes,
                            prepared.summary,
                            prepared.design_notes,
                        ),
                        Err(_) => (
                            StitchPlan::default(),
                            vec![(String::new(), "internal error while generating stitches".to_string())],
                            design.objects.iter().map(|o| o.id.clone()).collect(),
                            Default::default(),
                            None,
                            Vec::new(),
                        ),
                    };
                    let elapsed = started.elapsed();
                    let mut reports = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inkstitch_core::elements::explain::explain_design(&design))).unwrap_or_default();
                    for (index, extra) in notes {
                        if let Some(r) = reports.get_mut(index) {
                            r.notes.extend(extra);
                        }
                    }
                    if result_tx.send(PlanResult { revision, plan, issues, reports, order, order_summary, design_notes, elapsed }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .expect("spawn engine thread");
        Engine { tx, rx }
    }

    pub fn request(&self, revision: u64, design: Arc<Design>) {
        let _ = self.tx.send((revision, design));
    }
}

// ---------------------------------------------------------------- bridge

pub enum BridgeCommand {
    SetParams { ids: Vec<String>, params: Vec<(String, Option<String>)> },
    Select(Vec<String>),
    /// Re-read the document now.
    Refresh,
    SetLive(bool),
}

pub enum BridgeEvent {
    Status(ConnectionStatus),
    Snapshot(Box<Snapshot>),
    Selection(Vec<String>),
    Error(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConnectionStatus {
    Connecting,
    /// Affinity (or its MCP server) is not running.
    Unavailable(String),
    NoDocument,
    Connected { title: String },
}

pub struct Bridge {
    pub tx: Sender<BridgeCommand>,
    pub rx: Receiver<BridgeEvent>,
}

const POLL_INTERVAL: Duration = Duration::from_millis(400);
const RECONNECT_INTERVAL: Duration = Duration::from_secs(2);

impl Bridge {
    pub fn spawn(ctx: egui::Context) -> Bridge {
        let (tx, cmd_rx) = mpsc::channel::<BridgeCommand>();
        let (event_tx, rx) = mpsc::channel::<BridgeEvent>();
        std::thread::Builder::new()
            .name("affinity-bridge".into())
            .spawn(move || bridge_loop(cmd_rx, event_tx, ctx))
            .expect("spawn bridge thread");
        Bridge { tx, rx }
    }
}

impl Bridge {
    /// One that never connects, for pictures of the app.
    pub fn disconnected() -> Bridge {
        Bridge { tx: mpsc::channel().0, rx: mpsc::channel().1 }
    }
}

fn bridge_loop(cmd_rx: Receiver<BridgeCommand>, events: Sender<BridgeEvent>, ctx: egui::Context) {
    let send = |e: BridgeEvent| {
        let ok = events.send(e).is_ok();
        ctx.request_repaint();
        ok
    };
    let mut live = true;
    let mut last_status: Option<ConnectionStatus> = None;
    let mut status = |s: ConnectionStatus, send: &dyn Fn(BridgeEvent) -> bool| -> bool {
        if last_status.as_ref() != Some(&s) {
            last_status = Some(s.clone());
            return send(BridgeEvent::Status(s));
        }
        true
    };

    'outer: loop {
        // ---- connect
        let affinity = match Affinity::connect() {
            Ok(a) => a,
            Err(e) => {
                if !status(ConnectionStatus::Unavailable(e.to_string()), &send) {
                    return;
                }
                // keep draining commands so the channel does not grow
                let deadline = Instant::now() + RECONNECT_INTERVAL;
                while Instant::now() < deadline {
                    match cmd_rx.recv_timeout(Duration::from_millis(200)) {
                        Ok(BridgeCommand::SetLive(v)) => live = v,
                        Ok(_) => {}
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
                continue;
            }
        };

        // ---- connected
        let mut last_poll: Option<PollState> = None;
        let mut force_snapshot = true;
        loop {
            // commands first: user edits should feel immediate
            loop {
                match cmd_rx.try_recv() {
                    Ok(BridgeCommand::SetParams { ids, params }) => {
                        if let Err(e) = affinity.set_params(&ids, &params) {
                            send(BridgeEvent::Error(format!("could not save parameters to Affinity: {e}")));
                        }
                    }
                    Ok(BridgeCommand::Select(ids)) => {
                        if let Err(e) = affinity.select(&ids) {
                            send(BridgeEvent::Error(format!("could not select in Affinity: {e}")));
                        }
                    }
                    Ok(BridgeCommand::Refresh) => force_snapshot = true,
                    Ok(BridgeCommand::SetLive(v)) => {
                        live = v;
                        force_snapshot |= v;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            if !affinity.is_alive() {
                continue 'outer;
            }
            {
                match affinity.poll() {
                    Ok(state) => {
                        if !status(ConnectionStatus::Connected { title: state.title.clone() }, &send) {
                            return;
                        }
                        let changed = last_poll
                            .as_ref()
                            .map(|p| p.digest != state.digest || p.count != state.count || p.title != state.title || p.path != state.path)
                            .unwrap_or(true);
                        let selection_changed = last_poll.as_ref().map(|p| p.selection != state.selection).unwrap_or(true);
                        if !live && !force_snapshot {
                            // connected, but not following the document
                        } else if changed || force_snapshot {
                            match affinity.snapshot() {
                                Ok(snapshot) => {
                                    force_snapshot = false;
                                    if !send(BridgeEvent::Snapshot(Box::new(snapshot))) {
                                        return;
                                    }
                                }
                                Err(e) => {
                                    send(BridgeEvent::Error(format!("could not read the document: {e}")));
                                }
                            }
                        } else if selection_changed && !send(BridgeEvent::Selection(state.selection.clone())) {
                            return;
                        }
                        last_poll = Some(state);
                    }
                    Err(BridgeError::NoDocument) => {
                        last_poll = None;
                        force_snapshot = true;
                        if !status(ConnectionStatus::NoDocument, &send) {
                            return;
                        }
                    }
                    Err(BridgeError::Mcp(_)) => continue 'outer,
                    Err(e) => {
                        send(BridgeEvent::Error(e.to_string()));
                    }
                }
            }
            // wait for the next poll tick, waking early for commands
            match cmd_rx.recv_timeout(POLL_INTERVAL) {
                Ok(cmd) => {
                    // put it back in front by handling it on the next turn
                    match cmd {
                        BridgeCommand::SetParams { ids, params } => {
                            if let Err(e) = affinity.set_params(&ids, &params) {
                                send(BridgeEvent::Error(format!("could not save parameters to Affinity: {e}")));
                            }
                        }
                        BridgeCommand::Select(ids) => {
                            if let Err(e) = affinity.select(&ids) {
                                send(BridgeEvent::Error(format!("could not select in Affinity: {e}")));
                            }
                        }
                        BridgeCommand::Refresh => force_snapshot = true,
                        BridgeCommand::SetLive(v) => {
                            live = v;
                            force_snapshot |= v;
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}
