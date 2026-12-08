//! Los actores tokio de la demostración (IMP-04, IMP-05, IMP-06): cada uno es una tarea dueña de
//! su estado que llama a su función pura del núcleo. Las clases de mensaje:
//!
//! - **Control**, que nunca se pierde: `mpsc` sin límite para los pulsos de los contadores, las
//!   órdenes al enclavamiento, la radio, las entradas del puesto y las bajas del mundo. Enviar no
//!   espera nunca, así que no puede haber interbloqueos.
//! - **Estado**: `watch` con el último valor para las señales en la vía, el mundo, lo que ve el
//!   CTC y el puesto.
//! - **Informativo**: `mpsc` acotado con `try_send` para la instrumentación de los trenes; se
//!   pierde si el buzón está lleno o si llega con más de 1 s (COM-11).
//!
//! Cada actor atiende primero el control (`select!` con `biased`), y avisa si una de sus colas de
//! control pasa de [`QUEUE_ALARM`] mensajes.
//!
//! Todas las tareas comparten una señal de parada y quedan registradas, para poder esperarlas al
//! cerrar ([`Handles::shutdown`], IMP-15). Los canales no se cierran solos, porque cada actor
//! guarda emisores hacia los demás.

pub mod clock;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use thiserror::Error;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::domain::interlocking::{
    AxlePulse, Command, CtcState, Input, Interlocking, Output, TrainSpec,
};
use crate::domain::jitter::{self, TRAIN_LOOP};
use crate::domain::line::Line;
use crate::domain::log::LogEntry;
use crate::domain::post::{OperatorCommand, Post, PostInput, PostOutput};
use crate::domain::radio::{Call, Delivery, OrderMessage, Radio};
use crate::domain::rng::SplitMix64;
use crate::domain::signals::Trackside;
use crate::domain::train::{Body, DriverParams, Train};
use crate::domain::train_id::TrainNumber;
use crate::domain::world::World;
use clock::{Clock, ClockControl, TimeFactor};

/// El periodo medio del bucle de control del tren, en tiempo simulado (TMP-02, IMP-03).
pub const TRAIN_PERIOD: Duration = Duration::from_millis(200);
/// El mayor dt de una iteración, en tiempo simulado (TMP-02).
pub const MAX_DT: f64 = 1.0;
/// El periodo de los temporizadores del puesto, en tiempo simulado.
pub const POST_PERIOD: Duration = Duration::from_secs(1);
/// La edad máxima de la instrumentación (COM-11).
pub const TELEMETRY_TTL: SignedDuration = SignedDuration::from_secs(1);
/// La capacidad del buzón de instrumentación.
pub const TELEMETRY_CAPACITY: usize = 256;
/// La profundidad de una cola de control que dispara la alarma (IMP-04).
pub const QUEUE_ALARM: usize = 1_000;

/// Lo que necesita la simulación para arrancar.
#[derive(Clone, Debug)]
pub struct Config {
    pub line: Arc<Line>,
    pub start: Timestamp,
    pub factor: TimeFactor,
    pub seed: u64,
    pub traffic: bool,
    pub params: DriverParams,
}

/// La instrumentación de un tren (COM-11).
#[derive(Clone, Debug)]
enum Telemetry {
    Body(Body, Timestamp),
    Note(LogEntry),
}

/// Lo que la radio recibe de los trenes y del puesto.
#[derive(Debug)]
enum RadioInput {
    Register {
        number: TrainNumber,
        label: String,
        inbox: mpsc::UnboundedSender<OrderMessage>,
    },
    Deregister {
        number: TrainNumber,
    },
    Order {
        number: TrainNumber,
        message: OrderMessage,
    },
    Call {
        number: TrainNumber,
        call: Call,
    },
}

/// Lo que se publica para el puesto de mando web.
#[derive(Clone, Debug)]
pub struct Watches {
    pub ctc: watch::Receiver<Arc<CtcState>>,
    pub world: watch::Receiver<Arc<World>>,
    pub post: watch::Receiver<Arc<Post>>,
}

/// Las tareas de la simulación: se paran con la misma señal y se pueden esperar.
#[derive(Clone, Debug, Default)]
struct Actors {
    tracker: TaskTracker,
    stop: CancellationToken,
}

impl Actors {
    /// Lanza un actor. Con la orden de parar, se suelta, con su estado y sus canales, en su
    /// siguiente espera: ninguno espera a medias de atender un mensaje.
    fn spawn(&self, actor: impl Future<Output = ()> + Send + 'static) {
        self.tracker
            .spawn(self.stop.clone().run_until_cancelled_owned(actor));
    }
}

/// Lo que queda fuera de los actores: las órdenes del operador, el reloj y lo publicado.
#[derive(Debug)]
pub struct Handles {
    post: mpsc::UnboundedSender<PostInput>,
    pub clock: ClockControl,
    pub watches: Watches,
    pub line: Arc<Line>,
    seed: u64,
    connections: AtomicU64,
    actors: Actors,
}

/// El puesto ya no existe: la simulación ha terminado.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("la simulación ha terminado")]
pub struct Stopped;

impl Handles {
    /// Envía una orden del operador al puesto.
    pub fn command(&self, command: OperatorCommand) -> Result<(), Stopped> {
        self.post
            .send(PostInput::Operator(command))
            .map_err(|_| Stopped)
    }

    /// Anota en el registro algo que no viene de un actor, como un cambio del factor de tiempo.
    pub fn note(&self, entry: LogEntry) -> Result<(), Stopped> {
        self.post.send(PostInput::Log(entry)).map_err(|_| Stopped)
    }

    pub fn now(&self) -> Timestamp {
        self.clock.clock().now()
    }

    /// Detiene los actores y los trenes, y vuelve cuando no queda ninguna de sus tareas (IMP-15).
    pub async fn shutdown(&self) {
        self.actors.stop.cancel();
        self.actors.tracker.close();
        self.actors.tracker.wait().await;
    }

    /// La secuencia de dispersión de una conexión nueva al panel, distinta en cada una (TMP-10).
    pub fn connection_jitter(&self) -> SplitMix64 {
        let connection = self.connections.fetch_add(1, Ordering::Relaxed);
        // Desde el final, para no coincidir con los números de tren.
        jitter::stream(self.seed, u64::MAX - connection)
    }
}

/// Avisa una vez cuando una cola de control pasa del umbral (IMP-04).
fn queue_alarm(
    len: usize,
    raised: &mut bool,
    queue: &str,
    clock: &Clock,
    post: &mpsc::UnboundedSender<PostInput>,
) {
    if len > QUEUE_ALARM && !*raised {
        *raised = true;
        let text = format!("Cola de control de {queue} con {len} mensajes");
        // Si el puesto ya no existe, no hay a quién avisar.
        let _ = post.send(PostInput::Log(LogEntry::error(clock.now(), text)));
    } else if len <= QUEUE_ALARM {
        *raised = false;
    }
}

/// Lo que comparten los trenes: canales hacia los demás actores y lo que observan de la vía.
#[derive(Clone)]
struct TrainContext {
    line: Arc<Line>,
    params: DriverParams,
    clock: Clock,
    seed: u64,
    pulses: mpsc::UnboundedSender<AxlePulse>,
    radio: mpsc::UnboundedSender<RadioInput>,
    telemetry: mpsc::Sender<Telemetry>,
    gone: mpsc::UnboundedSender<TrainNumber>,
    trackside: watch::Receiver<Arc<Trackside>>,
    world: watch::Receiver<Arc<World>>,
    actors: Actors,
}

impl TrainContext {
    /// Empieza el ciclo de vida de un tren: se registra en la radio y lanza su tarea.
    fn spawn(&self, spec: &TrainSpec) {
        let train = Train::new(spec);
        let (inbox_tx, inbox) = mpsc::unbounded_channel();
        // Si la radio ya no existe, el tren circula sin ella.
        let _ = self.radio.send(RadioInput::Register {
            number: train.number,
            label: train.label(),
            inbox: inbox_tx,
        });
        self.actors.spawn(train_actor(train, self.clone(), inbox));
    }
}

/// El tren: itera cada 200 ms de media de tiempo simulado, con dispersión (TMP-10), hasta que
/// llega o se retira (especificación, c).
async fn train_actor(
    mut train: Train,
    ctx: TrainContext,
    mut inbox: mpsc::UnboundedReceiver<OrderMessage>,
) {
    let mut clock = ctx.clock.clone();
    let mut last = clock.now();
    let mut rng = jitter::stream(ctx.seed, u64::from(train.number.0));
    loop {
        let (next_rng, wait) = jitter::between(rng, TRAIN_LOOP);
        rng = next_rng;
        clock
            .sleep(Duration::try_from(wait).unwrap_or(TRAIN_PERIOD))
            .await;
        let now = clock.now();
        let dt = now.duration_since(last).as_secs_f64().clamp(0.0, MAX_DT);
        if dt <= 0.0 {
            continue;
        }
        last = now;
        let orders: Vec<OrderMessage> = std::iter::from_fn(|| inbox.try_recv().ok()).collect();
        let trackside = Arc::clone(&ctx.trackside.borrow());
        let tail_ahead = ctx
            .world
            .borrow()
            .tail_ahead(train.track, train.head, train.number, now);
        let (next, step) = train.tick(&ctx.line, &ctx.params, dt, &orders, &trackside, tail_ahead);
        let number = next.number;
        // Los envíos de control no fallan mientras el receptor exista; si no existe, la
        // simulación está terminando.
        step.pulses.into_iter().for_each(|pulse| {
            let _ = ctx.pulses.send(pulse);
        });
        step.calls.into_iter().for_each(|call| {
            let _ = ctx.radio.send(RadioInput::Call { number, call });
        });
        // Lo informativo se pierde si el buzón está lleno (COM-11).
        step.notes.into_iter().for_each(|note| {
            let _ = ctx
                .telemetry
                .try_send(Telemetry::Note(LogEntry::info(now, note)));
        });
        let _ = ctx.telemetry.try_send(Telemetry::Body(next.body(), now));
        if next.finished {
            let _ = ctx.radio.send(RadioInput::Deregister { number });
            let _ = ctx.gone.send(number);
            return;
        }
        train = next;
    }
}

/// El enclavamiento: atiende pulsos y órdenes y publica la vía y lo que ve el CTC.
async fn interlocking_actor(
    mut interlocking: Interlocking,
    mut pulses: mpsc::UnboundedReceiver<AxlePulse>,
    mut commands: mpsc::UnboundedReceiver<Command>,
    trackside: watch::Sender<Arc<Trackside>>,
    ctc: watch::Sender<Arc<CtcState>>,
    post: mpsc::UnboundedSender<PostInput>,
    trains: TrainContext,
) {
    let clock = trains.clock.clone();
    let mut raised = false;
    loop {
        let input = tokio::select! {
            biased;
            Some(pulse) = pulses.recv() => Input::Axle(pulse),
            Some(command) = commands.recv() => Input::Command(command),
            else => return,
        };
        queue_alarm(
            pulses.len(),
            &mut raised,
            "contadores de ejes",
            &clock,
            &post,
        );
        let version = interlocking.version();
        let (next, out) = interlocking.handle(input, clock.now());
        interlocking = next;
        if interlocking.version() != version {
            trackside.send_replace(Arc::new(interlocking.trackside()));
        }
        ctc.send_replace(Arc::new(interlocking.ctc()));
        for output in out {
            match output {
                Output::Spawn(spec) => trains.spawn(&spec),
                Output::Log(entry) => {
                    let _ = post.send(PostInput::Log(entry));
                }
                Output::Radio { number, order } => {
                    let _ = post.send(PostInput::Relay { number, order });
                }
            }
        }
    }
}

/// La red de radio: retrasa cada mensaje su latencia y lo entrega (COM-08).
async fn radio_actor(
    mut radio: Radio,
    mut input: mpsc::UnboundedReceiver<RadioInput>,
    post: mpsc::UnboundedSender<PostInput>,
    mut clock: Clock,
) {
    let mut inboxes: BTreeMap<TrainNumber, mpsc::UnboundedSender<OrderMessage>> = BTreeMap::new();
    let mut raised = false;
    loop {
        let wait = radio.next_due();
        let message = tokio::select! {
            biased;
            message = input.recv() => match message {
                Some(message) => Some(message),
                None => return,
            },
            () = async {
                match wait {
                    Some(at) => clock.sleep_until(at).await,
                    None => std::future::pending().await,
                }
            } => None,
        };
        queue_alarm(input.len(), &mut raised, "la radio", &clock, &post);
        let now = clock.now();
        radio = match message {
            Some(RadioInput::Register {
                number,
                label,
                inbox,
            }) => {
                inboxes.insert(number, inbox);
                let _ = post.send(PostInput::Registered { number, label });
                radio.register(number)
            }
            Some(RadioInput::Deregister { number }) => {
                inboxes.remove(&number);
                let _ = post.send(PostInput::Deregistered { number });
                radio.deregister(number)
            }
            Some(RadioInput::Order { number, message }) => {
                match radio.send_order(number, message, now) {
                    Ok(radio) => radio,
                    Err(radio) => {
                        let _ = post.send(PostInput::Unreachable {
                            number,
                            seq: message.seq,
                        });
                        radio
                    }
                }
            }
            Some(RadioInput::Call { number, call }) => radio.send_call(number, call, now),
            None => radio,
        };
        let (next, due) = radio.due(now);
        radio = next;
        for delivery in due {
            match delivery {
                Delivery::ToTrain { number, message } => {
                    if let Some(inbox) = inboxes.get(&number) {
                        let _ = inbox.send(message);
                    }
                }
                Delivery::ToPost { number, call } => {
                    let _ = post.send(PostInput::Call { number, call });
                }
            }
        }
    }
}

/// El puesto de mando: órdenes, llamadas, registro y temporizadores.
/// Hacia dónde envía el puesto.
struct PostLinks {
    /// Su propio buzón, para la alarma de cola.
    myself: mpsc::UnboundedSender<PostInput>,
    interlocking: mpsc::UnboundedSender<Command>,
    radio: mpsc::UnboundedSender<RadioInput>,
    view: watch::Sender<Arc<Post>>,
}

async fn post_actor(
    mut post: Post,
    line: Arc<Line>,
    mut input: mpsc::UnboundedReceiver<PostInput>,
    links: PostLinks,
    mut clock: Clock,
) {
    let mut next_tick = clock.now();
    let mut raised = false;
    loop {
        let message = tokio::select! {
            biased;
            message = input.recv() => match message {
                Some(message) => message,
                None => return,
            },
            () = clock.sleep_until(next_tick) => PostInput::Tick,
        };
        queue_alarm(input.len(), &mut raised, "el puesto", &clock, &links.myself);
        let now = clock.now();
        let tick_due = now >= next_tick;
        let inputs = if tick_due && message != PostInput::Tick {
            vec![message, PostInput::Tick]
        } else {
            vec![message]
        };
        if tick_due {
            let period = SignedDuration::try_from(POST_PERIOD).unwrap_or(SignedDuration::ZERO);
            next_tick = now.checked_add(period).unwrap_or(now);
        }
        for message in inputs {
            let (next, out) = post.handle(message, &line, now);
            post = next;
            for output in out {
                match output {
                    PostOutput::Interlocking(command) => {
                        let _ = links.interlocking.send(command);
                    }
                    PostOutput::Radio { number, message } => {
                        let _ = links.radio.send(RadioInput::Order { number, message });
                    }
                    PostOutput::Logged(_) => {}
                }
            }
        }
        links.view.send_replace(Arc::new(post.clone()));
    }
}

/// El mundo: recibe la instrumentación y las bajas, publica los cuerpos y avisa de colisiones.
async fn world_actor(
    mut world: World,
    mut gone: mpsc::UnboundedReceiver<TrainNumber>,
    mut telemetry: mpsc::Receiver<Telemetry>,
    publish: watch::Sender<Arc<World>>,
    post: mpsc::UnboundedSender<PostInput>,
    clock: Clock,
) {
    loop {
        tokio::select! {
            biased;
            Some(number) = gone.recv() => world = world.remove(number),
            Some(message) = telemetry.recv() => {
                let now = clock.now();
                let fresh = |at: Timestamp| now.duration_since(at) <= TELEMETRY_TTL;
                match message {
                    Telemetry::Body(body, at) if fresh(at) => {
                        let (next, log) = world.update(body, at);
                        world = next;
                        log.into_iter().for_each(|entry| {
                            let _ = post.send(PostInput::Log(entry));
                        });
                    }
                    Telemetry::Note(entry) if fresh(entry.at) => {
                        let _ = post.send(PostInput::Log(entry));
                    }
                    Telemetry::Body(..) | Telemetry::Note(_) => {}
                }
            }
            else => return,
        }
        publish.send_replace(Arc::new(world.clone()));
    }
}

/// Arranca todos los actores en el runtime actual.
pub fn start(config: Config) -> Handles {
    let (control, clock) = clock::clock(config.start, config.factor);
    let interlocking = Interlocking::new(Arc::clone(&config.line));
    let (pulses_tx, pulses) = mpsc::unbounded_channel();
    let (commands_tx, commands) = mpsc::unbounded_channel();
    let (radio_tx, radio_rx) = mpsc::unbounded_channel();
    let (post_tx, post_rx) = mpsc::unbounded_channel();
    let (gone_tx, gone) = mpsc::unbounded_channel();
    let (telemetry_tx, telemetry) = mpsc::channel(TELEMETRY_CAPACITY);
    let (trackside_tx, trackside) = watch::channel(Arc::new(interlocking.trackside()));
    let (ctc_tx, ctc) = watch::channel(Arc::new(interlocking.ctc()));
    let (world_tx, world) = watch::channel(Arc::new(World::new()));
    let post = Post::new(config.start, config.seed, config.traffic);
    let (post_view_tx, post_view) = watch::channel(Arc::new(post.clone()));
    let actors = Actors::default();
    let trains = TrainContext {
        line: Arc::clone(&config.line),
        params: config.params,
        clock: clock.clone(),
        seed: config.seed,
        pulses: pulses_tx,
        radio: radio_tx.clone(),
        telemetry: telemetry_tx,
        gone: gone_tx,
        trackside,
        world: world.clone(),
        actors: actors.clone(),
    };
    actors.spawn(interlocking_actor(
        interlocking,
        pulses,
        commands,
        trackside_tx,
        ctc_tx,
        post_tx.clone(),
        trains,
    ));
    actors.spawn(radio_actor(
        Radio::new(),
        radio_rx,
        post_tx.clone(),
        clock.clone(),
    ));
    actors.spawn(post_actor(
        post,
        Arc::clone(&config.line),
        post_rx,
        PostLinks {
            myself: post_tx.clone(),
            interlocking: commands_tx,
            radio: radio_tx,
            view: post_view_tx,
        },
        clock.clone(),
    ));
    actors.spawn(world_actor(
        World::new(),
        gone,
        telemetry,
        world_tx,
        post_tx.clone(),
        clock,
    ));
    Handles {
        post: post_tx,
        clock: control,
        watches: Watches {
            ctc,
            world,
            post: post_view,
        },
        line: config.line,
        seed: config.seed,
        connections: AtomicU64::new(0),
        actors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::line::Track;
    use crate::domain::radio::Order;
    use crate::domain::rolling_stock::TrainKind;
    use crate::fixtures;

    fn config(traffic: bool) -> Config {
        let stations = fixtures::line().stations()[..4].to_vec();
        Config {
            line: Arc::new(Line::new("corta", stations).expect("línea válida")),
            start: fixtures::start(),
            factor: TimeFactor::One,
            seed: 3,
            traffic,
            params: DriverParams::default(),
        }
    }

    async fn wait(seconds: u64) {
        tokio::time::sleep(Duration::from_secs(seconds)).await;
    }

    fn log(handles: &Handles) -> Vec<String> {
        handles
            .watches
            .post
            .borrow()
            .log()
            .map(|e| e.text.clone())
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn imp_06_the_actors_run_a_train_across_the_line() {
        let handles = start(config(false));
        assert_eq!(
            handles.command(OperatorCommand::Dispatch {
                track: Track::V1,
                kind: TrainKind::Regional,
            }),
            Ok(())
        );
        wait(150).await;
        let ctc = Arc::clone(&handles.watches.ctc.borrow());
        assert_eq!(ctc.trains.len(), 1);
        assert!(ctc.trains[0].head_canton.is_some_and(|c| c.0 >= 1));
        let world = Arc::clone(&handles.watches.world.borrow());
        let body = world.bodies().next().expect("el tren está en el mundo");
        assert!(body.v > 0.0);
        assert_eq!(handles.note(LogEntry::info(handles.now(), "nota")), Ok(()));
        wait(3_600).await;
        let log = log(&handles);
        assert!(
            log.iter()
                .any(|t| t == "RE 101 ha llegado a Alcázar de San Juan"),
            "{log:?}"
        );
        assert!(handles.watches.ctc.borrow().trains.is_empty());
        assert!(handles.watches.world.borrow().bodies().next().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn com_08_radio_orders_go_through_the_actors_with_their_latency() {
        let handles = start(config(false));
        handles
            .command(OperatorCommand::Dispatch {
                track: Track::V2,
                kind: TrainKind::Intercity,
            })
            .expect("el puesto existe");
        wait(30).await;
        handles
            .command(OperatorCommand::Radio {
                number: TrainNumber(102),
                order: Order::Stop,
            })
            .expect("el puesto existe");
        handles
            .command(OperatorCommand::Radio {
                number: TrainNumber(500),
                order: Order::Stop,
            })
            .expect("el puesto existe");
        wait(120).await;
        let log = log(&handles);
        assert!(
            log.iter().any(|t| t == "IC 102 repite: orden de parada"),
            "{log:?}"
        );
        assert!(
            log.iter()
                .any(|t| t.ends_with("500 no está registrado en la radio"))
        );
        let world = Arc::clone(&handles.watches.world.borrow());
        assert_eq!(world.bodies().next().map(|b| b.v), Some(0.0));
        handles.clock.set_factor(TimeFactor::Ten);
        handles
            .command(OperatorCommand::Radio {
                number: TrainNumber(102),
                order: Order::Withdraw,
            })
            .expect("el puesto existe");
        wait(5).await;
        let log = self::log(&handles);
        assert!(
            log.iter()
                .any(|t| t.starts_with("Contadores restablecidos tras retirar IC 102")),
            "{log:?}"
        );
        assert!(
            handles.watches.ctc.borrow().tracks[1]
                .occupied
                .iter()
                .all(|&o| !o)
        );
    }

    /// Las tareas vivas del runtime del test, tras dejar que las que acaban terminen.
    async fn tasks() -> usize {
        wait(1).await;
        tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks()
    }

    #[tokio::test(start_paused = true)]
    async fn imp_16_finished_and_withdrawn_trains_leave_no_task_behind() {
        let handles = start(config(false));
        assert_eq!(tasks().await, 4, "los cuatro actores");
        let dispatch = |track| {
            let kind = TrainKind::Regional;
            handles.command(OperatorCommand::Dispatch { track, kind })
        };
        assert_eq!(dispatch(Track::V1), Ok(()));
        assert_eq!(dispatch(Track::V2), Ok(()));
        assert_eq!(tasks().await, 6);
        let withdraw = OperatorCommand::Radio {
            number: TrainNumber(102),
            order: Order::Withdraw,
        };
        assert_eq!(handles.command(withdraw), Ok(()));
        wait(60).await;
        assert_eq!(tasks().await, 5, "el retirado ya no tiene tarea");
        wait(3_600).await;
        assert_eq!(tasks().await, 4, "el que llega, tampoco");
    }

    #[tokio::test(start_paused = true)]
    async fn imp_15_shutdown_ends_every_task() {
        let handles = start(config(true));
        wait(30).await;
        assert!(tasks().await > 4, "hay trenes en marcha");
        // En pausa, los trenes duermen sin temporizador: también tienen que terminar.
        handles.clock.set_paused(true);
        handles.shutdown().await;
        assert_eq!(tasks().await, 0);
        let note = LogEntry::info(handles.now(), "tarde");
        assert_eq!(handles.note(note), Err(Stopped));
        handles.shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn tmp_07_automatic_traffic_runs_in_the_actors() {
        let handles = start(config(true));
        wait(10).await;
        assert_eq!(handles.watches.ctc.borrow().trains.len(), 2);
        handles.clock.set_paused(true);
        let before = handles.now();
        wait(600).await;
        assert_eq!(handles.now(), before, "en pausa no pasa el tiempo simulado");
        handles.clock.set_paused(false);
    }

    #[tokio::test(start_paused = true)]
    async fn imp_04_a_deep_control_queue_raises_one_alarm() {
        let (control, clock) = clock::clock(fixtures::start(), clock::TimeFactor::One);
        let (post, mut rx) = mpsc::unbounded_channel();
        let mut raised = false;
        queue_alarm(QUEUE_ALARM + 1, &mut raised, "prueba", &clock, &post);
        queue_alarm(QUEUE_ALARM + 2, &mut raised, "prueba", &clock, &post);
        let Ok(PostInput::Log(entry)) = rx.try_recv() else {
            panic!("no hay alarma");
        };
        assert_eq!(entry.text, "Cola de control de prueba con 1001 mensajes");
        assert!(rx.try_recv().is_err(), "una sola alarma");
        queue_alarm(0, &mut raised, "prueba", &clock, &post);
        assert!(!raised);
        drop(control);
    }
}
