// Naygo — watchers de carpeta por panel (Fase 5A): vigilan la carpeta abierta de cada panel
// Files y aplican los cambios sin re-listar, resaltando los archivos nuevos un tiempo.
// Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
// SPDX-License-Identifier: MIT
//
// Bajo consumo: el watcher de cada carpeta corre en su propio hilo (crate notify, vía
// platform::dir_watch) y está dormido salvo cuando hay un cambio real, que despierta la UI con
// el `waker`. El hilo de UI nunca hace I/O: solo drena el canal en el tick.

use naygo_core::fs_model::Entry;
use naygo_core::listing::DirEvent;
use naygo_platform::dir_watch::{self, Waker};
use std::collections::{BTreeMap, HashMap};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

/// ¿Sigue vigente una marca hecha en `at`? Criterio único de todo el índice: vigente mientras
/// `now - at` (en segundos enteros) sea menor que `secs`. Una marca "del futuro" (at > now) tiene
/// antigüedad 0 y vale si `secs > 0`.
fn mark_is_live(at: Instant, secs: u64, now: Instant) -> bool {
    now.duration_since(at).as_secs() < secs
}

/// Hash estable de una ruta para la firma del conjunto (mismo criterio de igualdad que `PathBuf`).
fn path_hash(path: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    h.finish()
}

/// Recorrido de `FreshIndex::by_time` (instante + desempate → ruta).
type MarkIter<'a> = Box<dyn Iterator<Item = (&'a (Instant, u64), &'a PathBuf)> + 'a>;

/// La marca vigente (la más reciente) de una ruta fresca.
struct FreshMark {
    at: Instant,
    /// Desempate en `by_time` entre marcas del mismo instante (un lote entero comparte `now`).
    seq: u64,
    hash: u64,
}

/// Rutas frescas de UN panel, indexadas por ruta (consulta O(1)) y por instante (vencimientos en
/// orden). Cada ruta guarda solo su marca más reciente: es la que decide si sigue fresca, su
/// antigüedad y cuándo vence. Con la ventana de 5 min y miles de llegadas (copiar una carpeta
/// grande) el trabajo por tick ya no crece con el cuadrado de la ventana.
#[derive(Default)]
struct FreshIndex {
    by_path: HashMap<PathBuf, FreshMark>,
    /// (instante, seq) → ruta, en orden de llegada. Las vencidas forman siempre un PREFIJO.
    by_time: BTreeMap<(Instant, u64), PathBuf>,
    next_seq: u64,
    /// XOR de `hash` de TODAS las rutas de `by_path` (incluidas las vencidas aún sin podar).
    /// Mantenerlo al insertar/podar evita ordenar las rutas en cada tick para firmar el conjunto.
    xor: u64,
}

impl FreshIndex {
    /// Registra `path` como recién aparecida en `now`. Si ya estaba, gana la marca más reciente.
    fn mark(&mut self, path: PathBuf, now: Instant) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        if let Some(mark) = self.by_path.get_mut(&path) {
            if now < mark.at {
                return; // una marca más vieja no pisa la vigente
            }
            self.by_time.remove(&(mark.at, mark.seq));
            mark.at = now;
            mark.seq = seq;
            self.by_time.insert((now, seq), path);
            return;
        }
        let hash = path_hash(&path);
        self.xor ^= hash;
        self.by_time.insert((now, seq), path.clone());
        self.by_path.insert(path, FreshMark { at: now, seq, hash });
    }

    fn get_live(&self, path: &Path, secs: u64, now: Instant) -> Option<&FreshMark> {
        self.by_path
            .get(path)
            .filter(|mark| mark_is_live(mark.at, secs, now))
    }

    /// Límite de vigencia: una marca está vigente sii su instante es MAYOR que el límite. `None`
    /// = todas vigentes (el límite cae antes del origen de `Instant`). Equivale a `mark_is_live`
    /// para `secs > 0` (`as_secs() < secs` ⇔ `now - at < secs` ⇔ `at > now - secs`).
    fn cutoff(secs: u64, now: Instant) -> Option<Instant> {
        now.checked_sub(Duration::from_secs(secs))
    }

    /// Marcas vencidas en `now` (prefijo de `by_time`). Con `secs == 0` todas lo están.
    fn expired(&self, secs: u64, now: Instant) -> MarkIter<'_> {
        if secs == 0 {
            return Box::new(self.by_time.iter());
        }
        match Self::cutoff(secs, now) {
            Some(cut) => Box::new(
                self.by_time
                    .range((Bound::Unbounded, Bound::Included((cut, u64::MAX)))),
            ),
            None => Box::new(std::iter::empty()),
        }
    }

    /// Marcas vigentes en `now`, de la más antigua a la más reciente.
    fn live(&self, secs: u64, now: Instant) -> MarkIter<'_> {
        if secs == 0 {
            return Box::new(std::iter::empty());
        }
        match Self::cutoff(secs, now) {
            Some(cut) => Box::new(
                self.by_time
                    .range((Bound::Excluded((cut, u64::MAX)), Bound::Unbounded)),
            ),
            None => Box::new(self.by_time.iter()),
        }
    }

    /// Quita las marcas vencidas. O(vencidas · log k): solo toca el prefijo vencido.
    fn prune(&mut self, secs: u64, now: Instant) {
        while let Some((&(at, _), _)) = self.by_time.first_key_value() {
            if secs > 0 && mark_is_live(at, secs, now) {
                break;
            }
            let Some((_, path)) = self.by_time.pop_first() else {
                break;
            };
            if let Some(mark) = self.by_path.remove(&path) {
                self.xor ^= mark.hash;
            }
        }
    }

    /// Firma del conjunto vigente: 0 si está vacío. Tras `prune` (lo hace el tick antes de firmar)
    /// no hay vencidas y es O(1); sin podar descuenta el prefijo vencido, así que el resultado es
    /// el mismo con o sin poda.
    fn signature(&self, secs: u64, now: Instant) -> u64 {
        use std::hash::{Hash, Hasher};
        if secs == 0 {
            return 0;
        }
        let mut xor = self.xor;
        let mut expired = 0usize;
        for (_, path) in self.expired(secs, now) {
            if let Some(mark) = self.by_path.get(path) {
                xor ^= mark.hash;
                expired += 1;
            }
        }
        let live = self.by_path.len() - expired;
        if live == 0 {
            return 0;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        live.hash(&mut h);
        xor.hash(&mut h);
        h.finish() | 1
    }

    /// Instante en que vence la próxima marca vigente (la más antigua de las vigentes).
    fn next_expiry(&self, secs: u64, now: Instant) -> Option<Instant> {
        self.live(secs, now)
            .next()
            .map(|(&(at, _), _)| at + Duration::from_secs(secs))
    }
}

/// Un lote de eventos del watcher con la metadata YA resuelta en el hilo relay: la UI aplica
/// los cambios sin tocar el disco. Antes el tick hacía un `fs::metadata` por archivo cambiado,
/// así que un lote grande (Dropbox sincronizando) convertía el tick en una ráfaga de syscalls
/// bloqueantes.
pub struct WatchBatch {
    generation: u64,
    pub events: Vec<DirEvent>,
    /// Entry pre-construido por ruta de evento que lo necesita (Created/Modified/Renamed→to);
    /// `None` = la ruta ya no existe al momento de resolver. Las rutas de Removed/Renamed→from
    /// no se resuelven (no hace falta).
    pub resolved: HashMap<PathBuf, Option<Entry>>,
}

/// Cerrar o navegar solo señala cancelación: no espera I/O ni el destructor nativo.
struct RelayHandle {
    canceled: Arc<AtomicBool>,
    wake: Sender<Vec<DirEvent>>,
}

impl Drop for RelayHandle {
    fn drop(&mut self) {
        self.canceled.store(true, Ordering::Release);
        let _ = self.wake.send(Vec::new());
    }
}

fn forward_batch(
    tx: &Sender<(u64, WatchBatch)>,
    pane: u64,
    generation: u64,
    events: Vec<DirEvent>,
    waker: &Waker,
) -> bool {
    let batch = WatchBatch {
        generation,
        resolved: resolve_entries(&events),
        events,
    };
    if tx.send((pane, batch)).is_err() {
        return false;
    }
    // Esta es la cola FINAL: cuando la UI despierta ya puede consumir la metadata.
    waker();
    true
}

/// Resuelve los `Entry` de las rutas de `events` que los necesitan (Created / Modified /
/// Renamed→to), haciendo el I/O de metadata. Corre en el hilo relay del watcher, NUNCA en el
/// de UI. Pura y testeable.
fn resolve_entries(events: &[DirEvent]) -> HashMap<PathBuf, Option<Entry>> {
    let mut out = HashMap::new();
    for ev in events {
        let p = match ev {
            DirEvent::Created(p) | DirEvent::Modified(p) => Some(p),
            DirEvent::Renamed { to, .. } => Some(to),
            DirEvent::Removed(_) => None,
        };
        if let Some(p) = p {
            // Metadata del propio enlace (no del destino), igual que el listado.
            out.entry(p.clone())
                .or_insert_with(|| naygo_core::listing::entry_at(p));
        }
    }
    out
}

/// Vigila las carpetas abiertas (una por panel) y junta los eventos en un canal común,
/// etiquetados por PaneId. Cada panel guarda su `WatchHandle` (Drop = deja de vigilar). Las
/// rutas recién aparecidas se recuerdan con su instante para pintarlas resaltadas un tiempo.
pub struct Watchers {
    handles: HashMap<u64, RelayHandle>, // clave: PaneId.0
    tx: Sender<(u64, WatchBatch)>,
    rx: Receiver<(u64, WatchBatch)>,
    /// Rutas resaltadas (recién aparecidas) con su marca más reciente, por panel.
    fresh: HashMap<u64, FreshIndex>,
    /// La carpeta que vigila cada panel (para no re-vigilar la misma y detectar cambios).
    watched_dir: HashMap<u64, PathBuf>,
    generations: HashMap<u64, u64>,
    next_generation: u64,
}

impl Watchers {
    pub fn new() -> Watchers {
        let (tx, rx) = channel();
        Watchers {
            handles: HashMap::new(),
            tx,
            rx,
            fresh: HashMap::new(),
            watched_dir: HashMap::new(),
            generations: HashMap::new(),
            next_generation: 0,
        }
    }

    /// (Re)empieza a vigilar `dir` para el panel `pane`. Reemplaza el watcher anterior (su Drop
    /// lo detiene). `waker` despierta la UI dormida al llegar un evento.
    pub fn watch(&mut self, pane: u64, dir: PathBuf, waker: Waker) {
        // Adaptar el canal de dir_watch (Vec<DirEvent>) a nuestro canal etiquetado por panel:
        // un hilo liviano reenvía cada lote agregándole el PaneId. El MISMO hilo resuelve la
        // metadata de cada ruta (`resolve_entries`), así el tick de UI no hace syscalls.
        let (pane_tx, pane_rx) = channel::<Vec<DirEvent>>();
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        self.generations.insert(pane, generation);
        // Despertar DESPUÉS de resolver metadata y publicar en el canal que lee la UI.
        // El wake del productor original se adelantaba al relay y podía perderse en reposo.
        let canceled = Arc::new(AtomicBool::new(false));
        self.handles.insert(
            pane,
            RelayHandle {
                canceled: canceled.clone(),
                wake: pane_tx.clone(),
            },
        );
        self.watched_dir.insert(pane, dir.clone());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            // Tanto registrar la carpeta como liberar el watcher pueden bloquear en red.
            let _watch = dir_watch::watch(&dir, pane_tx, Arc::new(|| {}));
            // Registro completado: reconciliar la ventana entre snapshot y watcher listo.
            // Un lote vacío es una invalidación, no un evento de archivo inventado.
            if canceled.load(Ordering::Acquire)
                || !forward_batch(&tx, pane, generation, Vec::new(), &waker)
            {
                return;
            }
            while let Ok(events) = pane_rx.recv() {
                if canceled.load(Ordering::Acquire)
                    || !forward_batch(&tx, pane, generation, events, &waker)
                {
                    break;
                }
            }
        });
    }

    /// Deja de vigilar el panel `pane` (Drop del handle detiene el watcher).
    pub fn unwatch(&mut self, pane: u64) {
        self.handles.remove(&pane);
        self.fresh.remove(&pane);
        self.watched_dir.remove(&pane);
        self.generations.remove(&pane);
    }

    /// La carpeta que está vigilando el panel `pane` ahora mismo (para detectar cambios de
    /// carpeta y re-vigilar). `None` si no lo vigila.
    pub fn current_dir(&self, pane: u64) -> Option<&Path> {
        self.watched_dir.get(&pane).map(|p| p.as_path())
    }

    /// Los paneles que tienen un watcher activo (para podar los que ya no existen).
    pub fn watched_panes(&self) -> Vec<u64> {
        self.handles.keys().copied().collect()
    }

    /// Drena los eventos pendientes: devuelve (pane, lote con metadata resuelta) acumulados
    /// sin bloquear.
    pub fn drain(&mut self) -> Vec<(u64, WatchBatch)> {
        let mut out = Vec::new();
        while let Ok(item) = self.rx.try_recv() {
            // Un relay antiguo puede terminar después de navegar o cerrar el panel.
            if self.generations.get(&item.0) == Some(&item.1.generation) {
                out.push(item);
            }
        }
        out
    }

    /// Registra rutas nuevas para resaltar en el panel `pane`.
    pub fn mark_fresh(&mut self, pane: u64, paths: Vec<PathBuf>, now: Instant) {
        if paths.is_empty() {
            return;
        }
        let index = self.fresh.entry(pane).or_default();
        for p in paths {
            index.mark(p, now);
        }
    }

    /// ¿La ruta está resaltada (su marca más reciente tiene menos de `secs`)? Solo lectura (no
    /// limpia): la usa `rows_of` que es `&self`. La limpieza de vencidas la hace el tick vía
    /// `prune`. O(1): el tick la llama una vez por ruta de `highlighted`.
    pub fn is_fresh_ro(&self, pane: u64, path: &Path, secs: u64, now: Instant) -> bool {
        self.fresh
            .get(&pane)
            .is_some_and(|index| index.get_live(path, secs, now).is_some())
    }

    /// Antigüedad de la marca vigente MÁS RECIENTE de `path` en el panel `pane` (la ruta puede
    /// marcarse más de una vez). `None` si no está marcada o la marca ya venció. O(1).
    pub fn fresh_age(&self, pane: u64, path: &Path, secs: u64, now: Instant) -> Option<Duration> {
        self.fresh
            .get(&pane)?
            .get_live(path, secs, now)
            .map(|mark| now.saturating_duration_since(mark.at))
    }

    /// Limpia las rutas resaltadas vencidas de todos los paneles (la llama el tick). Solo toca
    /// las que vencen: sin vencimientos es O(paneles).
    pub fn prune(&mut self, secs: u64, now: Instant) {
        for index in self.fresh.values_mut() {
            index.prune(secs, now);
        }
    }

    /// Rutas del panel `pane` con resaltado vigente (cada ruta una vez). Es O(k) con k = rutas
    /// frescas del panel; no recorre el listado. Se usa al construir filas, no en cada tick.
    pub fn fresh_paths(&self, pane: u64, secs: u64, now: Instant) -> Vec<&Path> {
        self.fresh
            .get(&pane)
            .map(|index| {
                index
                    .live(secs, now)
                    .map(|(_, path)| path.as_path())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Firma del CONJUNTO de rutas frescas vigentes del panel. Solo cambia cuando empieza o vence
    /// un resaltado, así que `rows_signature` puede cachear mientras dura (antes devolvía `None`
    /// y cada tick reconstruía todas las filas). Independiente del orden y de re-marcas. Se
    /// mantiene incremental (XOR de hashes al marcar/podar): no ordena las rutas en cada tick.
    pub fn fresh_signature(&self, pane: u64, secs: u64, now: Instant) -> u64 {
        self.fresh
            .get(&pane)
            .map_or(0, |index| index.signature(secs, now))
    }

    /// Tiempo hasta que vence el próximo resaltado vigente (de cualquier panel). Permite que el
    /// tick duerma hasta ese instante en vez de seguir a 30 ms solo para apagar el resaltado.
    /// Vence la marca más reciente de cada ruta: una re-marca posterpone su vencimiento.
    pub fn next_fresh_expiry(&self, secs: u64, now: Instant) -> Option<Duration> {
        // `is_fresh_ro` usa segundos enteros: vence cuando `elapsed.as_secs() >= secs`, es decir
        // exactamente en `t + secs`.
        self.fresh
            .values()
            .filter_map(|index| index.next_expiry(secs, now))
            .min()
            .map(|at| at.saturating_duration_since(now))
    }
}

impl Default for Watchers {
    fn default() -> Self {
        Watchers::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn wake_observes_final_batch_with_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("new.txt");
        std::fs::write(&file, b"ready").unwrap();
        let (tx, rx) = channel();
        let rx = std::sync::Mutex::new(rx);
        let waker: Waker = Arc::new(move || {
            let (pane, batch): (u64, WatchBatch) = rx
                .lock()
                .unwrap()
                .try_recv()
                .expect("wake must follow enqueue");
            assert_eq!(pane, 7);
            assert_eq!(batch.generation, 3);
            assert_eq!(
                batch
                    .resolved
                    .values()
                    .next()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .size,
                Some(5)
            );
        });
        assert!(forward_batch(
            &tx,
            7,
            3,
            vec![DirEvent::Created(file)],
            &waker
        ));
    }

    #[test]
    fn old_generation_and_closed_pane_are_discarded() {
        let mut watchers = Watchers::new();
        watchers.generations.insert(7, 2);
        for (pane, generation) in [(7, 1), (7, 2), (8, 2)] {
            watchers
                .tx
                .send((
                    pane,
                    WatchBatch {
                        generation,
                        events: vec![],
                        resolved: HashMap::new(),
                    },
                ))
                .unwrap();
        }
        let batches = watchers.drain();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].1.generation, 2);
        watchers.unwatch(7);
        watchers
            .tx
            .send((
                7,
                WatchBatch {
                    generation: 2,
                    events: vec![],
                    resolved: HashMap::new(),
                },
            ))
            .unwrap();
        assert!(watchers.drain().is_empty());
    }

    #[test]
    fn fresh_caduca_por_tiempo() {
        let mut w = Watchers::new();
        let t0 = Instant::now();
        w.mark_fresh(1, vec![PathBuf::from("C:/a.txt")], t0);
        assert!(w.is_fresh_ro(1, Path::new("C:/a.txt"), 3, t0));
        let later = t0 + Duration::from_secs(5);
        assert!(!w.is_fresh_ro(1, Path::new("C:/a.txt"), 3, later));
        // prune limpia las vencidas.
        w.prune(3, later);
        assert!(w.fresh_paths(1, 3, later).is_empty());
    }

    #[test]
    fn firma_fresca_solo_cambia_al_empezar_o_vencer() {
        let mut w = Watchers::new();
        let t0 = Instant::now();
        assert_eq!(w.fresh_signature(1, 8, t0), 0);
        w.mark_fresh(1, vec![PathBuf::from("C:/a.txt")], t0);
        let s1 = w.fresh_signature(1, 8, t0);
        assert_ne!(s1, 0);
        // Mientras el conjunto vigente no cambia, la firma es estable (no depende de `now`).
        assert_eq!(
            w.fresh_signature(1, 8, t0 + Duration::from_millis(2500)),
            s1
        );
        // Marcar dos veces la misma ruta no cambia el conjunto.
        w.mark_fresh(
            1,
            vec![PathBuf::from("C:/a.txt")],
            t0 + Duration::from_secs(1),
        );
        assert_eq!(w.fresh_signature(1, 8, t0 + Duration::from_secs(1)), s1);
        let t2 = t0 + Duration::from_secs(2);
        w.mark_fresh(1, vec![PathBuf::from("C:/b.txt")], t2);
        let s2 = w.fresh_signature(1, 8, t2);
        assert_ne!(s2, s1);
        // Otro panel no afecta.
        assert_eq!(w.fresh_signature(2, 8, t2), 0);
        // Vence a.txt (las dos marcas): queda solo b.txt.
        let t9 = t0 + Duration::from_secs(9);
        assert_eq!(w.fresh_paths(1, 8, t9), vec![Path::new("C:/b.txt")]);
        assert_ne!(w.fresh_signature(1, 8, t9), s2);
        assert_eq!(w.fresh_signature(1, 0, t2), 0, "sin resaltado configurado");
    }

    #[test]
    fn fresh_age_da_la_marca_mas_reciente_y_vence_a_los_300_s() {
        let mut w = Watchers::new();
        let t0 = Instant::now();
        let p = PathBuf::from("C:/a.txt");
        w.mark_fresh(1, vec![p.clone()], t0);
        w.mark_fresh(1, vec![p.clone()], t0 + Duration::from_secs(60));
        let now = t0 + Duration::from_secs(120);
        assert_eq!(w.fresh_age(1, &p, 300, now), Some(Duration::from_secs(60)));
        assert_eq!(w.fresh_age(2, &p, 300, now), None);
        assert_eq!(w.fresh_age(1, &p, 300, t0 + Duration::from_secs(361)), None);
        // Vence la marca MÁS RECIENTE (t0+60 → t0+360): la de t0 ya no despierta el tick en
        // t0+300 para no cambiar nada (la ruta sigue fresca por la re-marca).
        assert_eq!(
            w.next_fresh_expiry(300, now),
            Some(Duration::from_secs(240)),
            "el tick duerme hasta el vencimiento de 5 min"
        );
    }

    /// Índice por ruta: insertar, re-marcar (gana la más reciente; una más vieja no la pisa) y
    /// vencer en el instante exacto de la marca vigente.
    #[test]
    fn indice_fresco_insertar_re_marcar_y_vencer() {
        let mut w = Watchers::new();
        let t0 = Instant::now();
        let a = PathBuf::from("C:/x/a.txt");
        let b = PathBuf::from("C:/x/b.txt");
        w.mark_fresh(1, vec![a.clone()], t0 + Duration::from_secs(10));
        assert!(w.is_fresh_ro(1, &a, 300, t0 + Duration::from_secs(10)));
        assert!(!w.is_fresh_ro(1, &b, 300, t0 + Duration::from_secs(10)));
        // Una marca más vieja que la vigente no la reemplaza.
        w.mark_fresh(1, vec![a.clone()], t0);
        assert_eq!(
            w.fresh_age(1, &a, 300, t0 + Duration::from_secs(20)),
            Some(Duration::from_secs(10))
        );
        // Re-marcar más tarde corre el vencimiento.
        w.mark_fresh(1, vec![a.clone()], t0 + Duration::from_secs(100));
        assert!(w.is_fresh_ro(1, &a, 300, t0 + Duration::from_secs(399)));
        assert!(!w.is_fresh_ro(1, &a, 300, t0 + Duration::from_secs(400)));
        assert_eq!(
            w.fresh_paths(1, 300, t0 + Duration::from_secs(120)).len(),
            1
        );
        // Vence exactamente en marca + secs (segundos enteros, igual que antes).
        assert!(w.is_fresh_ro(
            1,
            &a,
            300,
            t0 + Duration::from_secs(399) + Duration::from_millis(999)
        ));
        // Poda: en t0+400 a.txt sale del índice; b.txt (marcada después) queda.
        w.mark_fresh(1, vec![b.clone()], t0 + Duration::from_secs(200));
        w.prune(300, t0 + Duration::from_secs(400));
        assert_eq!(
            w.fresh_paths(1, 300, t0 + Duration::from_secs(400)),
            vec![b.as_path()]
        );
        assert_eq!(
            w.next_fresh_expiry(300, t0 + Duration::from_secs(400)),
            Some(Duration::from_secs(100))
        );
        // secs = 0 (prune(0) del re-listado) vacía todo.
        w.prune(0, t0);
        assert!(w.fresh_paths(1, 300, t0).is_empty());
        assert_eq!(w.fresh_signature(1, 300, t0), 0);
        assert_eq!(w.next_fresh_expiry(300, t0), None);
    }

    /// La firma solo cambia cuando cambia el conjunto vigente: re-marcar no la mueve, una ruta
    /// nueva o un vencimiento sí, y da lo mismo con o sin `prune` previo.
    #[test]
    fn firma_incremental_solo_cambia_con_el_conjunto() {
        let mut w = Watchers::new();
        let t0 = Instant::now();
        let a = PathBuf::from("C:/x/a.txt");
        let b = PathBuf::from("C:/x/b.txt");
        w.mark_fresh(1, vec![a.clone()], t0);
        let s_a = w.fresh_signature(1, 300, t0);
        assert_ne!(s_a, 0);
        w.mark_fresh(1, vec![a.clone()], t0 + Duration::from_secs(5));
        assert_eq!(w.fresh_signature(1, 300, t0 + Duration::from_secs(5)), s_a);
        w.mark_fresh(1, vec![b.clone()], t0 + Duration::from_secs(10));
        let s_ab = w.fresh_signature(1, 300, t0 + Duration::from_secs(10));
        assert_ne!(s_ab, s_a);
        // El orden de llegada no importa: otro panel con b y luego a firma igual.
        w.mark_fresh(2, vec![b.clone(), a.clone()], t0 + Duration::from_secs(10));
        assert_eq!(
            w.fresh_signature(2, 300, t0 + Duration::from_secs(10)),
            s_ab
        );
        // Vence a.txt (marca t0+5 → t0+305): sin podar, la firma ya es la de {b}.
        let t305 = t0 + Duration::from_secs(305);
        let sin_podar = w.fresh_signature(1, 300, t305);
        assert_ne!(sin_podar, s_ab);
        w.prune(300, t305);
        assert_eq!(w.fresh_signature(1, 300, t305), sin_podar);
        let mut solo_b = Watchers::new();
        solo_b.mark_fresh(1, vec![b.clone()], t0);
        assert_eq!(solo_b.fresh_signature(1, 300, t0), sin_podar);
        // Vence todo: 0.
        assert_eq!(w.fresh_signature(1, 300, t0 + Duration::from_secs(310)), 0);
    }

    /// I-1: 5.000 llegadas (copiar una carpeta plana de archivos chicos) dentro de la ventana de
    /// 5 min. Una pasada del tick (prune + `is_fresh_ro` por cada ruta de `highlighted` + firma +
    /// próximo vencimiento) es O(k): antes `is_fresh_ro` recorría todas las frescas (≈25 M
    /// comparaciones de rutas por pasada) y la firma ordenaba las 5.000 rutas. El tope de tiempo
    /// es holgado (debug, CI cargado); la versión cuadrática tarda órdenes de magnitud más.
    #[test]
    fn cinco_mil_llegadas_no_vuelven_cuadratica_la_pasada_del_tick() {
        let mut w = Watchers::new();
        let t0 = Instant::now();
        let paths: Vec<PathBuf> = (0..5_000)
            .map(|i| PathBuf::from(format!("C:/destino/archivo_{i:05}.txt")))
            .collect();
        // Lotes de 50 cada 300 ms, como los entrega el watcher.
        for (n, chunk) in paths.chunks(50).enumerate() {
            w.mark_fresh(
                1,
                chunk.to_vec(),
                t0 + Duration::from_millis(300 * n as u64),
            );
        }
        let now = t0 + Duration::from_secs(60);
        let start = Instant::now();
        let mut sigs = std::collections::HashSet::new();
        for _ in 0..20 {
            w.prune(300, now);
            assert!(paths.iter().all(|p| w.is_fresh_ro(1, p, 300, now)));
            sigs.insert(w.fresh_signature(1, 300, now));
            assert!(w.next_fresh_expiry(300, now).is_some());
        }
        let elapsed = start.elapsed();
        assert_eq!(sigs.len(), 1, "el conjunto no cambió: firma estable");
        assert!(
            elapsed < Duration::from_secs(2),
            "20 pasadas con 5.000 frescas tardaron {elapsed:?}"
        );
        // Pasado el primer lote (t0 + 300 s) vencen exactamente esas 50 rutas.
        let t = t0 + Duration::from_secs(300);
        w.prune(300, t);
        assert_eq!(w.fresh_paths(1, 300, t).len(), 4_950);
        assert_eq!(
            w.next_fresh_expiry(300, t),
            Some(Duration::from_millis(300))
        );
    }

    #[test]
    fn proximo_vencimiento_es_el_mas_cercano() {
        let mut w = Watchers::new();
        let t0 = Instant::now();
        assert_eq!(w.next_fresh_expiry(8, t0), None);
        w.mark_fresh(1, vec![PathBuf::from("C:/a.txt")], t0);
        w.mark_fresh(
            2,
            vec![PathBuf::from("C:/b.txt")],
            t0 + Duration::from_secs(3),
        );
        let now = t0 + Duration::from_secs(1);
        assert_eq!(w.next_fresh_expiry(8, now), Some(Duration::from_secs(7)));
        // Vencido a.txt, el próximo es b.txt.
        let now = t0 + Duration::from_secs(8);
        assert_eq!(w.next_fresh_expiry(8, now), Some(Duration::from_secs(3)));
        assert_eq!(w.next_fresh_expiry(8, t0 + Duration::from_secs(20)), None);
        assert_eq!(w.next_fresh_expiry(0, t0), None);
    }

    /// El watcher lee la metadata del ENLACE (no de su destino), igual que el listado: un
    /// junction a un destino caído se resuelve como carpeta en vez de desaparecer.
    #[cfg(windows)]
    #[test]
    fn resolve_entries_no_sigue_enlaces() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let link = tmp.path().join("link");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !made {
            return;
        }
        std::fs::remove_dir(&target).unwrap();
        let r = resolve_entries(&[DirEvent::Modified(link.clone())]);
        let e = r
            .get(&link)
            .and_then(|o| o.as_ref())
            .expect("el enlace se resuelve sin seguirlo");
        assert_eq!(e.kind, naygo_core::fs_model::EntryKind::Directory);
    }

    #[test]
    fn resolve_entries_resuelve_lo_que_lo_necesita() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.txt");
        std::fs::write(&file, b"hola").unwrap();
        let old = tmp.path().join("viejo.txt");
        let new = tmp.path().join("nuevo.txt");
        std::fs::write(&new, b"x").unwrap();
        let fantasma = tmp.path().join("borrado.txt");
        let events = vec![
            DirEvent::Created(file.clone()),
            DirEvent::Modified(file.clone()),
            DirEvent::Renamed {
                from: old.clone(),
                to: new.clone(),
            },
            DirEvent::Removed(fantasma.clone()),
        ];
        let r = resolve_entries(&events);
        // Created/Modified del archivo real: Entry con su tamaño (4 bytes).
        let e = r.get(&file).and_then(|o| o.as_ref()).expect("resuelto");
        assert_eq!(e.size, Some(4));
        // Renamed→to se resuelve; Renamed→from y Removed NO (no hace falta para aplicarlos).
        assert!(r.get(&new).and_then(|o| o.as_ref()).is_some());
        assert!(!r.contains_key(&old), "el origen del rename no se lee");
        assert!(!r.contains_key(&fantasma), "un Removed no se lee");
        // Ruta inexistente (Created de algo que ya desapareció): Some(None), tolerante.
        let events = vec![DirEvent::Created(fantasma.clone())];
        let r = resolve_entries(&events);
        assert!(matches!(r.get(&fantasma), Some(None)));
    }
}
