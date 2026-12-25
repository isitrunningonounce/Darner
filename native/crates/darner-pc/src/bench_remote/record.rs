//! The benchmark record (`DARNER_BENCH_CSV=<file>`): one row for every frame the window shows, with the names Classic's has
//! (`crates/darner-gpu/src/bench.rs`), so the kit's report reads both. What this program has no figure for has no column here.
//!
//! The thread that shows the frames only hands a row on; another writes them. A file that is there already is not written over.
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::remote::Tags;

const HEADER: &str = "present,unix_us,elapsed_ms,frame_ms,tag_present,tag_seg,tag_x,tag_y,tag_z,tag_heading,tag_speed,tag_spare,tag_seq,\
                      draws,vram_used_mb,vram_budget_mb,shared_used_mb,rows_lost";
const QUEUED: usize = 1024;
const FLUSHED: Duration = Duration::from_millis(250);
/// The card's memory is asked for in every so many-th row.
const MEMORY: u64 = 16;

struct Row {
    n: u64,
    unix_us: u64,
    elapsed: Duration,
    took: Duration,
    tags: Option<(u64, Tags)>,
    draws: u64,
    memory: Option<[u64; 3]>,
    lost: u64,
}

struct Record {
    rows: SyncSender<Row>,
    began: Instant,
    drawn: AtomicU64,
    lost: AtomicU64,
}

static RECORD: OnceLock<Record> = OnceLock::new();

pub(super) fn begins() {
    let Some(path) = std::env::var_os("DARNER_BENCH_CSV").filter(|path| !path.is_empty()).map(PathBuf::from) else { return };
    let file = match File::create_new(&path) {
        Ok(file) => file,
        Err(e) => return tracing::warn!("bench: no record, {} could not be made: {e}", path.display()),
    };
    let (rows, theirs) = sync_channel(QUEUED);
    let writes = move || {
        if let Err(e) = write(theirs, BufWriter::new(file)) {
            tracing::warn!("bench: the record ends here: {e}");
        }
    };
    if let Err(e) = std::thread::Builder::new().name("bench-record".into()).spawn(writes) {
        return tracing::warn!("bench: no record: {e}");
    }
    let _ = RECORD.set(Record { rows, began: Instant::now(), drawn: AtomicU64::new(0), lost: AtomicU64::new(0) });
    tracing::info!("bench: every frame goes into {}", path.display());
}

pub(super) fn unix_us() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64)
}

pub(super) fn frame(n: u64, took: Duration, drawn: u64, tags: Option<(u64, Tags)>, memory: fn() -> Option<[u64; 3]>) {
    let Some(record) = RECORD.get() else { return };
    let draws = drawn.saturating_sub(record.drawn.swap(drawn, Relaxed));
    let memory = if n % MEMORY == 0 { memory() } else { None };
    let row = Row { n, unix_us: unix_us(), elapsed: record.began.elapsed(), took, tags, draws, memory, lost: record.lost.load(Relaxed) };
    if record.rows.try_send(row).is_err() {
        record.lost.fetch_add(1, Relaxed);
    }
}

/// Until nobody can send any more.
fn write(rows: Receiver<Row>, mut to: impl Write) -> std::io::Result<()> {
    writeln!(to, "{HEADER}")?;
    loop {
        match rows.recv_timeout(FLUSHED) {
            Ok(row) => writeln!(to, "{}", line(&row))?,
            Err(RecvTimeoutError::Timeout) => to.flush()?,
            Err(RecvTimeoutError::Disconnected) => return to.flush(),
        }
        if rows_flush_due() {
            to.flush()?;
        }
    }
}

/// Once in [`FLUSHED`]: frames come faster than that, and the kit may end the program at any time.
fn rows_flush_due() -> bool {
    thread_local!(static LAST: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) });
    LAST.with(|last| {
        let due = last.get().is_none_or(|at| at.elapsed() >= FLUSHED);
        if due {
            last.set(Some(Instant::now()));
        }
        due
    })
}

fn line(row: &Row) -> String {
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let tags = row.tags.map_or(",,,,,,,,".into(), |(at, t)| {
        let f = |i: usize| f32::from_bits(t[i]);
        format!("{at},{},{:.3},{:.3},{:.3},{:.2},{:.2},{:.2},{}", t[1], f(2), f(3), f(4), f(5), f(6), f(7), t[0])
    });
    let memory = row.memory.map_or(",,".into(), |m| m.map(|bytes| (bytes >> 20).to_string()).join(","));
    format!("{},{},{:.3},{:.3},{tags},{},{memory},{}", row.n, row.unix_us, ms(row.elapsed), ms(row.took), row.draws, row.lost)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_has_as_many_cells_as_the_header() {
        let f = f32::to_bits;
        let tags: Tags = [6, 2, f(1.5), f(-2.0), f(10.0), f(90.0), f(20.0), f(8.0)];
        let row = |tags, memory| Row {
            n: 7,
            unix_us: 5,
            elapsed: Duration::from_millis(1500),
            took: Duration::from_micros(20_500),
            tags,
            draws: 9000,
            memory,
            lost: 0,
        };
        let full = row(Some((7, tags)), Some([9 << 30, 15 << 30, 1 << 30]));
        assert_eq!(line(&full), "7,5,1500.000,20.500,7,2,1.500,-2.000,10.000,90.00,20.00,8.00,6,9000,9216,15360,1024,0");
        for row in [full, row(None, None)] {
            assert_eq!(line(&row).split(',').count(), HEADER.split(',').count());
        }
        let (rows, theirs) = sync_channel(4);
        rows.send(row(None, None)).unwrap();
        drop(rows);
        let mut file = Vec::new();
        write(theirs, &mut file).unwrap();
        assert_eq!(String::from_utf8(file).unwrap().lines().count(), 2);
    }
}
