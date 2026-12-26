//! The title's own debug camera (build 1.0.2.1), for noclip, Free look and the free camera: a
//! camera made by a script function is refused outside the title's photo modes. Darner's
//! (`darner-gpu/src/route.rs`, GPL-3.0-or-later). Everything is read through `ReadProcessMemory`
//! and written only to memory seen to be the director's.

use std::sync::atomic::{AtomicBool, Ordering};

use super::direct::read;

/// The dev camera: the director's pointer, its vtable, the frame template.
const D_PTR: u64 = 0x098c_1488;
const D_VTABLE: u64 = 0x065b_1c60;
const FRAME_TEMPLATE: u64 = 0x0a02_cf40;
const FRAME_LEN: usize = 0xb0;
/// The side of a cell of the title's positions, in metres.
const CELL: f64 = 32.0;

/// One holder at a time.
static HELD: AtomicBool = AtomicBool::new(false);

pub(super) struct DevCamera {
    d: u64,
    st0: u64,
    template: [u8; FRAME_LEN],
}

/// Whether `[a, a + len)` is committed memory that can be read (read-only pages pass: the
/// layer's own guards make title memory so and serve a store to it).
fn usable(a: u64, len: u64) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery};
    let mut at = a;
    while at < a + len {
        // SAFETY: plain data, filled by the query below.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a plain query of our own address space into a local.
        let got = unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
        if got == 0 || info.State != MEM_COMMIT || info.Protect & (PAGE_GUARD | PAGE_NOACCESS) != 0 {
            return false;
        }
        let end = info.BaseAddress as u64 + info.RegionSize as u64;
        if end <= at {
            return false;
        }
        at = end;
    }
    true
}

/// A position in the title's cell form: x and y inside the cell, z, then the cell's two numbers.
fn cell_row(p: [f64; 3]) -> [u8; 16] {
    let cx = (p[0] / CELL).round_ties_even();
    let cy = (p[1] / CELL).round_ties_even();
    let mut row = [0u8; 16];
    row[0..4].copy_from_slice(&((p[0] - cx * CELL) as f32).to_le_bytes());
    row[4..8].copy_from_slice(&((p[1] - cy * CELL) as f32).to_le_bytes());
    row[8..12].copy_from_slice(&(p[2] as f32).to_le_bytes());
    row[12..14].copy_from_slice(&(cx as i16).to_le_bytes());
    row[14..16].copy_from_slice(&(cy as i16).to_le_bytes());
    row
}

/// The camera's three rows (right, forward, up) for `heading` and `pitch` in degrees.
fn camera_rows(heading: f64, pitch: f64) -> [[f64; 3]; 3] {
    let (a, e) = (heading.to_radians(), pitch.to_radians());
    let f = [e.cos() * a.cos(), e.cos() * a.sin(), e.sin()];
    let r = [a.sin(), -a.cos(), 0.0];
    let u = [r[1] * f[2] - r[2] * f[1], r[2] * f[0] - r[0] * f[2], r[0] * f[1] - r[1] * f[0]];
    [r, f, u]
}

/// One camera frame from the template.
fn frame(template: &[u8; FRAME_LEN], pos: [f64; 3], heading: f64, pitch: f64) -> [u8; FRAME_LEN] {
    let mut fb = *template;
    for (k, row) in camera_rows(heading, pitch).iter().enumerate() {
        for (j, x) in row.iter().enumerate() {
            fb[16 * k + 4 * j..16 * k + 4 * j + 4].copy_from_slice(&(*x as f32).to_le_bytes());
        }
    }
    fb[0x30..0x40].copy_from_slice(&cell_row(pos));
    fb[0x70..0x74].copy_from_slice(&500.0f32.to_le_bytes());
    fb[0x74..0x78].copy_from_slice(&0.0f32.to_le_bytes());
    fb
}

impl DevCamera {
    /// The director of the title image at `image`, when it is there and nobody has it.
    pub(super) fn take(image: u64) -> Option<Self> {
        if HELD.swap(true, Ordering::SeqCst) {
            return None;
        }
        let taken = Self::find(image);
        if taken.is_none() {
            HELD.store(false, Ordering::SeqCst);
        }
        taken
    }

    fn find(image: u64) -> Option<Self> {
        let d = read::<u64>((image + D_PTR) as usize)?;
        if !super::direct::plausible(d as usize) || !usable(d, 0x260) || read::<u64>(d as usize)?.wrapping_sub(image) != D_VTABLE {
            return None;
        }
        let st0 = read::<u64>((d + 0x258) as usize)?;
        let mut template = [0u8; FRAME_LEN];
        for (k, part) in template.chunks_exact_mut(8).enumerate() {
            part.copy_from_slice(&read::<u64>((image + FRAME_TEMPLATE) as usize + 8 * k)?.to_le_bytes());
        }
        Some(Self { d, st0, template })
    }

    fn write(&self, at: u64, bytes: &[u8]) {
        for (k, b) in bytes.iter().enumerate() {
            // SAFETY: inside the director, seen committed and to be one when it was taken; the
            // title keeps it as long as it runs, and this is the thread that updates it.
            unsafe { ((self.d + at) as *mut u8).add(k).write_volatile(*b) };
        }
    }

    /// Shows the title's picture from `pos` (world metres, z up), facing `heading` degrees
    /// (from +x towards +y) and `pitch` degrees up.
    pub(super) fn put(&self, pos: [f64; 3], heading: f64, pitch: f64) {
        let fb = frame(&self.template, pos, heading, pitch);
        self.write(0x20, &fb);
        self.write(0x180, &fb);
        self.write(0x258, &1i32.to_le_bytes());
        self.write(0x25d, &[0, 0]);
    }

    /// Gives the title its camera back.
    pub(super) fn release(self) {
        self.write(0x258, &self.st0.to_le_bytes());
        HELD.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_is_split_into_its_cell() {
        let row = cell_row([100.0, -70.0, 12.5]);
        let at = |i: usize| f32::from_le_bytes(row[i..i + 4].try_into().unwrap());
        let cell = |i: usize| f64::from(i16::from_le_bytes(row[i..i + 2].try_into().unwrap()));
        assert_eq!((f64::from(at(0)) + cell(12) * CELL, f64::from(at(4)) + cell(14) * CELL, at(8)), (100.0, -70.0, 12.5));
    }

    #[test]
    fn a_level_camera_facing_east_has_its_right_to_the_south() {
        let [r, f, u] = camera_rows(0.0, 0.0);
        assert!((f[0] - 1.0).abs() < 1e-9 && (r[1] + 1.0).abs() < 1e-9 && (u[2] - 1.0).abs() < 1e-9);
    }
}
