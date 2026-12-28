// Naygo — puente de los avisos internos (`tracing`) de core y platform al log de archivo.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// `core` y `platform` no conocen el log de la UI: emiten eventos `tracing`. Sin un suscriptor
// instalado, `tracing` los descarta en silencio y una configuración ilegible o una carpeta que no
// se pudo vigilar no dejaban rastro. Este suscriptor mínimo (sin dependencias nuevas) pasa los
// eventos de los crates de Naygo, de nivel INFO o más graves, a `logging::log_line`, que solo
// encola: se puede emitir desde el hilo de UI.

use std::fmt::Write as _;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tracing::field::{Field, Visit};
use tracing::span;
use tracing::{Event, Level, Metadata, Subscriber};

/// Tope de líneas por ventana. El log solo se recorta al arrancar y Naygo puede pasar días en la
/// bandeja: un aviso que se repite en bucle no debe hacer crecer el archivo sin límite. Los errores
/// tienen su propio tope, para que una ráfaga de avisos no esconda uno.
const MAX_LINES_PER_WINDOW: u32 = 60;
const WINDOW: Duration = Duration::from_secs(60);

/// Suscriptor que entrega cada aviso ya formateado a `sink`.
pub struct LogBridge<F> {
    sink: F,
    errors: Mutex<RateLimit>,
    notices: Mutex<RateLimit>,
}

impl<F: Fn(&str) + Send + Sync + 'static> LogBridge<F> {
    pub fn new(sink: F) -> Self {
        Self {
            sink,
            errors: Mutex::new(RateLimit::default()),
            notices: Mutex::new(RateLimit::default()),
        }
    }
}

/// Instala el puente para todo el proceso. Si ya hay un suscriptor global, lo conserva.
pub fn install() {
    let bridge = LogBridge::new(crate::logging::log_line);
    if tracing::subscriber::set_global_default(bridge).is_err() {
        crate::logging::log_line("avisos internos: ya había un suscriptor instalado");
    }
}

/// Solo los crates propios (`naygo`, `naygo_core`, `naygo_platform`…): las dependencias también
/// usan `tracing` y llenarían el log con detalles que no ayudan a diagnosticar Naygo.
fn is_naygo_target(target: &str) -> bool {
    let krate = target.split("::").next().unwrap_or_default();
    krate == "naygo" || krate.starts_with("naygo_")
}

impl<F: Fn(&str) + Send + Sync + 'static> Subscriber for LogBridge<F> {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        // En `tracing`, un nivel más grave es MENOR: ERROR < WARN < INFO < DEBUG < TRACE.
        metadata.is_event()
            && *metadata.level() <= Level::INFO
            && is_naygo_target(metadata.target())
    }

    fn event(&self, event: &Event<'_>) {
        let limit = if *event.metadata().level() == Level::ERROR {
            &self.errors
        } else {
            &self.notices
        };
        let admission = match limit.lock() {
            Ok(mut limit) => limit.admit(Instant::now()),
            Err(poisoned) => poisoned.into_inner().admit(Instant::now()),
        };
        let omitted = match admission {
            Admission::Write { omitted } => omitted,
            // Se anota al empezar a omitir: el total sólo se sabe si después llega otro aviso.
            Admission::DropFirst => {
                (self.sink)(
                    "[aviso] demasiados avisos internos: se omiten los que siguen en este minuto",
                );
                return;
            }
            Admission::Drop => return,
        };
        if omitted > 0 {
            (self.sink)(&format!(
                "[aviso] se omitieron {omitted} avisos internos por exceso"
            ));
        }
        (self.sink)(&format_event(event));
    }

    // Naygo no usa spans y `enabled` los rechaza; estos métodos existen porque el trait los exige.
    fn new_span(&self, _attributes: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}
    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}
    fn enter(&self, _span: &span::Id) {}
    fn exit(&self, _span: &span::Id) {}
}

fn format_event(event: &Event<'_>) -> String {
    let metadata = event.metadata();
    let mut fields = EventText::default();
    event.record(&mut fields);
    let mut line = format!(
        "[{}] {}: {}",
        level_name(metadata.level()),
        metadata.target(),
        fields.message
    );
    line.push_str(&fields.extra);
    line
}

fn level_name(level: &Level) -> &'static str {
    match *level {
        Level::ERROR => "error",
        Level::WARN => "aviso",
        Level::INFO => "info",
        Level::DEBUG => "debug",
        Level::TRACE => "trace",
    }
}

/// Texto de un evento: el mensaje y, aparte, sus campos como ` · nombre=valor`.
#[derive(Default)]
struct EventText {
    message: String,
    extra: String,
}

impl Visit for EventText {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_debug(field, &format_args!("{value}"));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let text = one_line(&format!("{value:?}"));
        if field.name() == "message" {
            self.message = text;
        } else {
            let _ = write!(self.extra, " · {}={text}", field.name());
        }
    }
}

/// Un nombre de archivo puede traer saltos de línea (en Linux): sin escaparlos, simularía otra
/// entrada del log.
fn one_line(text: &str) -> String {
    text.replace('\r', "\\r").replace('\n', "\\n")
}

#[derive(Debug, PartialEq, Eq)]
enum Admission {
    /// Se escribe; `omitted` son los avisos descartados en la ventana anterior.
    Write {
        omitted: u64,
    },
    /// Primer descarte de la ventana.
    DropFirst,
    Drop,
}

/// Limita las líneas por ventana de tiempo. Recibe el reloj para poder probarlo sin esperar.
#[derive(Default)]
struct RateLimit {
    window_start: Option<Instant>,
    written: u32,
    omitted: u64,
}

impl RateLimit {
    fn admit(&mut self, now: Instant) -> Admission {
        let expired = self
            .window_start
            .is_none_or(|start| now.saturating_duration_since(start) >= WINDOW);
        if expired {
            self.window_start = Some(now);
            self.written = 1;
            return Admission::Write {
                omitted: std::mem::take(&mut self.omitted),
            };
        }
        if self.written < MAX_LINES_PER_WINDOW {
            self.written += 1;
            return Admission::Write { omitted: 0 };
        }
        self.omitted += 1;
        if self.omitted == 1 {
            Admission::DropFirst
        } else {
            Admission::Drop
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Corre `body` con el puente activo solo en este hilo y devuelve lo que llegaría al log.
    fn captured(body: impl FnOnce()) -> Vec<String> {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = {
            let lines = lines.clone();
            move |line: &str| lines.lock().unwrap().push(line.to_string())
        };
        tracing::subscriber::with_default(LogBridge::new(sink), body);
        let lines = lines.lock().unwrap();
        lines.clone()
    }

    #[test]
    fn aviso_real_de_core_llega_al_log() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), "{ esto no es JSON").unwrap();

        let lines = captured(|| {
            let (_, recovered) = naygo_core::config::load_settings_flagged(dir.path());
            assert!(recovered);
        });

        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].starts_with("[aviso] naygo_core::config: config ilegible en "),
            "{lines:?}"
        );
        assert!(lines[0].contains("settings.json"), "{lines:?}");
    }

    #[test]
    fn incluye_nivel_origen_y_campos() {
        let lines = captured(|| {
            tracing::error!(target: "naygo_platform::x", codigo = 5, ruta = "a b", "falló");
            tracing::info!(target: "naygo_core::y", "migrado");
        });
        assert_eq!(
            lines,
            [
                "[error] naygo_platform::x: falló · codigo=5 · ruta=a b",
                "[info] naygo_core::y: migrado",
            ]
        );
    }

    #[test]
    fn descarta_dependencias_y_detalle_de_depuracion() {
        let lines = captured(|| {
            tracing::error!(target: "winit::platform", "ajeno");
            tracing::error!(target: "naygonauta::x", "ajeno con prefijo parecido");
            tracing::debug!(target: "naygo_core::x", "detalle");
        });
        assert!(lines.is_empty(), "{lines:?}");
    }

    #[test]
    fn un_salto_de_linea_no_simula_otra_entrada() {
        let lines = captured(|| {
            let name = "a\r\n[2026-01-01] falso";
            tracing::warn!(target: "naygo_core::x", ruta = %name, "no se pudo leer {name}");
        });
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].contains(['\r', '\n']), "{lines:?}");
    }

    #[test]
    fn una_rafaga_de_avisos_no_esconde_un_error_y_deja_constancia() {
        let lines = captured(|| {
            for _ in 0..MAX_LINES_PER_WINDOW + 20 {
                tracing::warn!(target: "naygo_core::x", "repetido");
            }
            tracing::error!(target: "naygo_core::x", "grave");
        });
        assert_eq!(lines.len(), MAX_LINES_PER_WINDOW as usize + 2);
        assert!(lines[lines.len() - 2].contains("se omiten los que siguen"));
        assert_eq!(lines[lines.len() - 1], "[error] naygo_core::x: grave");
    }

    #[test]
    fn un_aviso_en_bucle_no_llena_el_log() {
        let start = Instant::now();
        let mut limit = RateLimit::default();
        for _ in 0..MAX_LINES_PER_WINDOW {
            assert_eq!(limit.admit(start), Admission::Write { omitted: 0 });
        }
        assert_eq!(limit.admit(start), Admission::DropFirst);
        for _ in 1..500 {
            assert_eq!(limit.admit(start), Admission::Drop);
        }
        let later = start + WINDOW;
        assert_eq!(limit.admit(later), Admission::Write { omitted: 500 });
        assert_eq!(limit.admit(later), Admission::Write { omitted: 0 });
    }
}
