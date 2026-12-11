//! 常駐デーモン：起動の順序・単一イベントループ・受信口とシグナルのスレッド・停止の順序（設計書 §4.5）。

mod control_route;
mod control_ticket;
mod daemon_exit;
mod daemon_ports;
mod daemon_process;
mod daemon_runner;
mod instance_lock;
mod listener_closer;
mod listener_set;
mod loop_message;
mod offline_status;
mod production_ports;
mod shutdown_plan;
mod shutdown_signal;
mod signal_thread;
mod startup_sequence;
mod status_text;
mod system_clock;

pub use control_ticket::ControlTicket;
pub use daemon_exit::DaemonExit;
pub use daemon_ports::DaemonPorts;
pub use daemon_process::DaemonProcess;
pub use daemon_runner::DaemonRunner;
pub use instance_lock::InstanceLock;
pub use listener_closer::ListenerCloser;
pub use listener_set::ListenerSet;
pub use loop_message::LoopMessage;
pub use offline_status::OfflineStatus;
pub use production_ports::ProductionPorts;
pub use shutdown_plan::ShutdownPlan;
pub use shutdown_signal::ShutdownSignal;
pub use signal_thread::SignalThread;
pub use startup_sequence::StartupSequence;
pub use status_text::status_text;
pub use system_clock::SystemClock;
