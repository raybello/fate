//! GPU pass timing with timestamp queries, where the adapter has them.
//!
//! Each timed pass writes a begin and an end timestamp. After the frame is
//! submitted the results are copied to a read-back buffer and mapped; a later
//! frame (or [`GpuTimer::wait`]) reads them. While a read-back is in flight,
//! frames are not timed.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const MAX_QUERIES: u32 = 64;
const IDLE: u8 = 0;
const MAPPING: u8 = 1;
const READY: u8 = 2;

pub(super) struct GpuTimer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    period_ns: f32,
    state: Arc<AtomicU8>,
    /// Labels of the passes timed in the frame being recorded.
    labels: Vec<&'static str>,
    /// Labels of the frame whose results are in flight.
    in_flight: Vec<&'static str>,
    /// Whether the current frame is being timed.
    active: bool,
    /// Last results: per label, summed, in ms.
    pub last: Vec<(&'static str, f32)>,
    /// Last frame's span, first pass begin to last pass end, in ms.
    pub span: Option<f32>,
    /// Non-overlapping wall-clock GPU time added by the post stack after the
    /// scene pass, in ms (accurate on tile-based GPUs where passes overlap).
    pub post_span: Option<f32>,
}

impl GpuTimer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let size = u64::from(MAX_QUERIES) * 8;
        Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("gpu timer"),
                ty: wgpu::QueryType::Timestamp,
                count: MAX_QUERIES,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gpu timer resolve"),
                size,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readback: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gpu timer readback"),
                size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            period_ns: queue.get_timestamp_period(),
            state: Arc::new(AtomicU8::new(IDLE)),
            labels: Vec::new(),
            in_flight: Vec::new(),
            active: false,
            last: Vec::new(),
            span: None,
            post_span: None,
        }
    }

    /// Starts recording a frame: timed if no read-back is in flight.
    pub fn begin_frame(&mut self) {
        self.labels.clear();
        self.active = self.state.load(Ordering::Acquire) == IDLE;
    }

    /// Timestamp writes for a pass labelled `label`, if this frame is timed.
    pub fn pass(&mut self, label: &'static str) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let i = self.labels.len() as u32 * 2;
        if !self.active || i + 2 > MAX_QUERIES {
            return None;
        }
        self.labels.push(label);
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(i),
            end_of_pass_write_index: Some(i + 1),
        })
    }

    /// Timestamp writes for a compute pass labelled `label`, if this frame is timed.
    pub fn compute_pass(
        &mut self,
        label: &'static str,
    ) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        let i = self.labels.len() as u32 * 2;
        if !self.active || i + 2 > MAX_QUERIES {
            return None;
        }
        self.labels.push(label);
        Some(wgpu::ComputePassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(i),
            end_of_pass_write_index: Some(i + 1),
        })
    }

    /// Records the resolve and copy at the end of the frame.
    pub fn resolve(&mut self, enc: &mut wgpu::CommandEncoder) {
        if !self.active || self.labels.is_empty() {
            return;
        }
        let n = self.labels.len() as u32 * 2;
        enc.resolve_query_set(&self.set, 0..n, &self.resolve, 0);
        enc.copy_buffer_to_buffer(&self.resolve, 0, &self.readback, 0, u64::from(n) * 8);
    }

    /// After submit: starts mapping the read-back.
    pub fn after_submit(&mut self) {
        if !self.active || self.labels.is_empty() {
            return;
        }
        self.in_flight = std::mem::take(&mut self.labels);
        self.state.store(MAPPING, Ordering::Release);
        let state = self.state.clone();
        self.readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                state.store(if r.is_ok() { READY } else { IDLE }, Ordering::Release);
            });
        self.active = false;
    }

    /// Reads finished results, if any.
    pub fn collect(&mut self) {
        if self.state.load(Ordering::Acquire) != READY {
            return;
        }
        {
            let n = self.in_flight.len() * 2;
            let data = self
                .readback
                .slice(..(n as u64 * 8))
                .get_mapped_range()
                .expect("timer read-back is mapped");
            let ticks: Vec<u64> = data
                .as_chunks::<8>()
                .0
                .iter()
                .map(|b| u64::from_le_bytes(*b))
                .collect();
            let mut out: Vec<(&'static str, f32)> = Vec::new();
            for (k, label) in self.in_flight.iter().enumerate() {
                let (a, b) = (ticks[2 * k], ticks[2 * k + 1]);
                let ms = b.saturating_sub(a) as f32 * self.period_ns / 1e6;
                match out.iter_mut().find(|(l, _)| l == label) {
                    Some(e) => e.1 += ms,
                    None => out.push((label, ms)),
                }
            }
            self.last = out;
            let first = ticks.iter().step_by(2).copied().min();
            let last = ticks.iter().skip(1).step_by(2).copied().max();
            self.span = first
                .zip(last)
                .map(|(a, b)| b.saturating_sub(a) as f32 * self.period_ns / 1e6);
            let scene_end = self
                .in_flight
                .iter()
                .enumerate()
                .filter(|(_, l)| matches!(**l, "scene" | "impact"))
                .map(|(k, _)| ticks[2 * k + 1])
                .max();
            let post_end = self
                .in_flight
                .iter()
                .enumerate()
                .filter(|(_, l)| {
                    matches!(
                        **l,
                        "bloom" | "exposure" | "tonemap" | "post" | "dof" | "volumetric"
                    )
                })
                .map(|(k, _)| ticks[2 * k + 1])
                .max();
            self.post_span = scene_end
                .zip(post_end)
                .map(|(s, p)| p.saturating_sub(s) as f32 * self.period_ns / 1e6);
        }
        self.readback.unmap();
        self.state.store(IDLE, Ordering::Release);
    }

    /// Blocks until the frame in flight has its results (screenshots and
    /// captures, which want this frame's numbers).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(&mut self, device: &wgpu::Device) {
        if self.state.load(Ordering::Acquire) == MAPPING {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
        }
        self.collect();
    }
}
