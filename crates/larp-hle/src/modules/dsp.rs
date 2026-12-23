//! The console's audio DSP (`chad.dll`): streams that convolve blocks of
//! float samples with an impulse response (reverb), or run other block
//! transforms, on a coprocessor.
//!
//! A title connects once with a memory block for the DSP, activates
//! streams, and submits one command per block (gains, an input and an
//! output buffer). Activation hands back a status block whose second word is
//! the ticket of the last completed command and whose fourth is its result;
//! the title checks it one block later and treats a late command as an
//! overrun. Commands complete when submitted here.
//!
//! Mono 1024-sample convolution streams are computed on the CPU using
//! partitioned frequency-domain convolution with a 2048-point radix-2 FFT.
//! Unsupported stream kinds, channel counts, or block sizes output silence.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{Ordering, fence};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;

const CONVOLUTION: u32 = 1;
/// Option bits that need a stereo stream, and one convolution refuses.
const STEREO_OPTIONS: u32 = 2 | 8;
const NOT_FOR_CONVOLUTION: u32 = 4;

const BLOCK_SIZE: usize = 1024;
const FFT_SIZE: usize = 2048;
const HALF_BINS: usize = 1024;
const FFT_LOG2: u32 = 11;
const IR_SENTINEL: u32 = 0xFFFF_ACE1;
// Unscaled 2048-point FFT + full Hermitian-symmetric IFFT sums to FFT_SIZE (not FFT_SIZE/2);
// 2.0 / FFT_SIZE doubled every reverb sample (+6 dB overdrive clipping).
const IFFT_SCALE: f32 = 1.0 / (FFT_SIZE as f32);
/// Output past this (far past full scale): the block is silence and the
/// convolution starts again.
const LOUDEST: f32 = 16.0;

/// `LARP_AUDIO_REVERB_OVERLAP` (on; `=0` off): each reverb block adds the part
/// of the last block's convolution that spills into it ([`Layout`]); off, it is
/// dropped as before (larp-dilih 1.3, #233: crackle wherever there is reverb).
fn reverb_overlap() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("LARP_AUDIO_REVERB_OVERLAP").is_ok_and(|v| v.trim() == "0"))
}

/// Which half of its `FFT_SIZE`-sample transform a partition's response sits in,
/// read off the response at activation (larp-dilih 1.3, #233). A block's
/// input fills the first half (the second is zeros), so each block's
/// convolution is `FFT_SIZE` samples long: one half is this block's output, the
/// other spills into the next block's (overlap-add).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    /// Response in the second half (a block's delay built in): this
    /// block's output is the second half, the first half spills into the next.
    Late,
    /// Response in the first half: the first half is this block's, the second spills.
    Early,
    /// Neither half clearly, or `LARP_AUDIO_REVERB_OVERLAP=0`: the second
    /// half alone, as before (the spill dropped, a jump at every block
    /// edge, heard as crackle).
    Second,
}

/// Energy share of the response's second halves (the first 4 partitions;
/// the rest decay alike) and the layout it says: a half needs 90 %.
fn layout(ir: &[f32], partitions: usize) -> (Layout, f32) {
    let mut re = Box::new([0f32; FFT_SIZE]);
    let mut im = Box::new([0f32; FFT_SIZE]);
    let (mut first, mut second) = (0f64, 0f64);
    for h in ir.chunks_exact(FFT_SIZE).take(partitions.min(4)) {
        // Bin 0's second word may carry the Nyquist bin; both are left out here.
        (re[0], im[0]) = (h[0], 0.0);
        (re[HALF_BINS], im[HALF_BINS]) = (0.0, 0.0);
        for b in 1..HALF_BINS {
            (re[b], im[b]) = (h[2 * b], h[2 * b + 1]);
            (re[FFT_SIZE - b], im[FFT_SIZE - b]) = (re[b], -im[b]);
        }
        fft(&mut re, &mut im, true);
        first += re[..BLOCK_SIZE].iter().map(|&s| f64::from(s).powi(2)).sum::<f64>();
        second += re[BLOCK_SIZE..].iter().map(|&s| f64::from(s).powi(2)).sum::<f64>();
    }
    let share = if first + second > 0.0 { (second / (first + second)) as f32 } else { 0.5 };
    let layout = match share {
        s if s >= 0.9 => Layout::Late,
        s if s <= 0.1 => Layout::Early,
        _ => Layout::Second,
    };
    (layout, share)
}

struct FftPlan {
    bit_rev: [u16; FFT_SIZE],
    fwd_re: Vec<f32>,
    fwd_im: Vec<f32>,
    inv_re: Vec<f32>,
    inv_im: Vec<f32>,
}

static FFT_PLAN: OnceLock<FftPlan> = OnceLock::new();

fn fft_plan() -> &'static FftPlan {
    FFT_PLAN.get_or_init(|| {
        let mut bit_rev = [0u16; FFT_SIZE];
        let shift = u16::BITS - FFT_LOG2;
        for i in 0..FFT_SIZE {
            bit_rev[i] = (i as u16).reverse_bits() >> shift;
        }
        let mut fwd_re = Vec::with_capacity(FFT_SIZE - 1);
        let mut fwd_im = Vec::with_capacity(FFT_SIZE - 1);
        let mut inv_re = Vec::with_capacity(FFT_SIZE - 1);
        let mut inv_im = Vec::with_capacity(FFT_SIZE - 1);
        for stage in 0..FFT_LOG2 {
            let half = 1usize << stage;
            let len = (half << 1) as f64;
            for k in 0..half {
                let angle = 2.0 * std::f64::consts::PI * (k as f64) / len;
                let (sin, cos) = angle.sin_cos();
                let (c, s) = (cos as f32, sin as f32);
                fwd_re.push(c);
                fwd_im.push(-s);
                inv_re.push(c);
                inv_im.push(s);
            }
        }
        FftPlan {
            bit_rev,
            fwd_re,
            fwd_im,
            inv_re,
            inv_im,
        }
    })
}

#[cfg(target_arch = "x86_64")]
fn has_avx2_fma() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma"))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn fft_butterfly_block_avx2(
    are: &mut [f32],
    aim: &mut [f32],
    bre: &mut [f32],
    bim: &mut [f32],
    wr: &[f32],
    wi: &[f32],
) {
    use std::arch::x86_64::*;
    let len = are
        .len()
        .min(aim.len())
        .min(bre.len())
        .min(bim.len())
        .min(wr.len())
        .min(wi.len());
    let mut k = 0usize;
    while k + 8 <= len {
        unsafe {
            let ar = _mm256_loadu_ps(are.as_ptr().add(k));
            let ai = _mm256_loadu_ps(aim.as_ptr().add(k));
            let br = _mm256_loadu_ps(bre.as_ptr().add(k));
            let bi = _mm256_loadu_ps(bim.as_ptr().add(k));
            let cr = _mm256_loadu_ps(wr.as_ptr().add(k));
            let ci = _mm256_loadu_ps(wi.as_ptr().add(k));
            // tr = br*cr - bi*ci, ti = br*ci + bi*cr
            let tr = _mm256_fnmadd_ps(bi, ci, _mm256_mul_ps(br, cr));
            let ti = _mm256_fmadd_ps(br, ci, _mm256_mul_ps(bi, cr));
            _mm256_storeu_ps(are.as_mut_ptr().add(k), _mm256_add_ps(ar, tr));
            _mm256_storeu_ps(aim.as_mut_ptr().add(k), _mm256_add_ps(ai, ti));
            _mm256_storeu_ps(bre.as_mut_ptr().add(k), _mm256_sub_ps(ar, tr));
            _mm256_storeu_ps(bim.as_mut_ptr().add(k), _mm256_sub_ps(ai, ti));
        }
        k += 8;
    }
    if k < len {
        fft_butterfly_block(
            &mut are[k..len],
            &mut aim[k..len],
            &mut bre[k..len],
            &mut bim[k..len],
            &wr[k..len],
            &wi[k..len],
        );
    }
}

/// Register-tiled AVX2+FMA SoA partitioned complex MAC: accumulates 32 bins
/// (4 YMM real + 4 YMM imag) across all `num_partitions` before writing once.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn convolve_partitions_soa_avx2(
    ring_re: &[f32],
    ring_im: &[f32],
    ir_re: &[f32],
    ir_im: &[f32],
    ring_head: usize,
    num_partitions: usize,
    acc_re: &mut [f32],
    acc_im: &mut [f32],
) {
    use std::arch::x86_64::*;
    debug_assert_eq!(acc_re.len(), HALF_BINS);
    debug_assert_eq!(acc_im.len(), HALF_BINS);
    debug_assert!(ring_re.len() >= num_partitions * HALF_BINS);
    debug_assert!(ring_im.len() >= num_partitions * HALF_BINS);
    debug_assert!(ir_re.len() >= num_partitions * HALF_BINS);
    debug_assert!(ir_im.len() >= num_partitions * HALF_BINS);
    let rrp = ring_re.as_ptr();
    let rip = ring_im.as_ptr();
    let irp = ir_re.as_ptr();
    let iip = ir_im.as_ptr();
    let arp = acc_re.as_mut_ptr();
    let aip = acc_im.as_mut_ptr();
    let mut b = 0usize;
    while b < HALF_BINS {
        let mut ar0 = _mm256_setzero_ps();
        let mut ai0 = _mm256_setzero_ps();
        let mut ar1 = _mm256_setzero_ps();
        let mut ai1 = _mm256_setzero_ps();
        let mut ar2 = _mm256_setzero_ps();
        let mut ai2 = _mm256_setzero_ps();
        let mut ar3 = _mm256_setzero_ps();
        let mut ai3 = _mm256_setzero_ps();
        let mut slot = ring_head;
        for k in 0..num_partitions {
            let xoff = slot * HALF_BINS + b;
            let ioff = k * HALF_BINS + b;
            macro_rules! soa_cmac {
                ($ar:ident, $ai:ident, $o:expr) => {{
                    let xr = unsafe { _mm256_loadu_ps(rrp.add(xoff + $o)) };
                    let xi = unsafe { _mm256_loadu_ps(rip.add(xoff + $o)) };
                    let hr = unsafe { _mm256_loadu_ps(irp.add(ioff + $o)) };
                    let hi = unsafe { _mm256_loadu_ps(iip.add(ioff + $o)) };
                    $ar = _mm256_fmadd_ps(xr, hr, $ar);
                    $ar = _mm256_fnmadd_ps(xi, hi, $ar);
                    $ai = _mm256_fmadd_ps(xr, hi, $ai);
                    $ai = _mm256_fmadd_ps(xi, hr, $ai);
                }};
            }
            soa_cmac!(ar0, ai0, 0);
            soa_cmac!(ar1, ai1, 8);
            soa_cmac!(ar2, ai2, 16);
            soa_cmac!(ar3, ai3, 24);
            slot = if slot == 0 {
                num_partitions - 1
            } else {
                slot - 1
            };
        }
        unsafe {
            _mm256_storeu_ps(arp.add(b), ar0);
            _mm256_storeu_ps(aip.add(b), ai0);
            _mm256_storeu_ps(arp.add(b + 8), ar1);
            _mm256_storeu_ps(aip.add(b + 8), ai1);
            _mm256_storeu_ps(arp.add(b + 16), ar2);
            _mm256_storeu_ps(aip.add(b + 16), ai2);
            _mm256_storeu_ps(arp.add(b + 24), ar3);
            _mm256_storeu_ps(aip.add(b + 24), ai3);
        }
        b += 32;
    }
}

#[inline(always)]
fn fft_butterfly_block(
    are: &mut [f32],
    aim: &mut [f32],
    bre: &mut [f32],
    bim: &mut [f32],
    wr: &[f32],
    wi: &[f32],
) {
    let len = are
        .len()
        .min(aim.len())
        .min(bre.len())
        .min(bim.len())
        .min(wr.len())
        .min(wi.len());
    let are = &mut are[..len];
    let aim = &mut aim[..len];
    let bre = &mut bre[..len];
    let bim = &mut bim[..len];
    let wr = &wr[..len];
    let wi = &wi[..len];
    for k in 0..len {
        let (ar, ai) = (are[k], aim[k]);
        let (br, bi) = (bre[k], bim[k]);
        let (cr, ci) = (wr[k], wi[k]);
        let tr = br * cr - bi * ci;
        let ti = br * ci + bi * cr;
        are[k] = ar + tr;
        aim[k] = ai + ti;
        bre[k] = ar - tr;
        bim[k] = ai - ti;
    }
}

/// In-place radix-2 DIT FFT over split real/imaginary arrays (unnormalized for
/// both forward and inverse) with explicit AVX2+FMA dispatch for wide stages.
fn fft(re: &mut [f32; FFT_SIZE], im: &mut [f32; FFT_SIZE], inverse: bool) {
    let plan = fft_plan();
    for i in 0..FFT_SIZE {
        let j = plan.bit_rev[i] as usize;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let (tw_re, tw_im) = if inverse {
        (plan.inv_re.as_slice(), plan.inv_im.as_slice())
    } else {
        (plan.fwd_re.as_slice(), plan.fwd_im.as_slice())
    };
    // Stage 0 (half = 1): twiddle is (1.0, 0.0).
    for (rc, ic) in re.chunks_exact_mut(2).zip(im.chunks_exact_mut(2)) {
        let (ar, br) = (rc[0], rc[1]);
        let (ai, bi) = (ic[0], ic[1]);
        rc[0] = ar + br;
        rc[1] = ar - br;
        ic[0] = ai + bi;
        ic[1] = ai - bi;
    }
    // Stage 1 (half = 2): two butterflies per 4-element block.
    let (c0r, c0i, c1r, c1i) = (tw_re[1], tw_im[1], tw_re[2], tw_im[2]);
    for (rc, ic) in re.chunks_exact_mut(4).zip(im.chunks_exact_mut(4)) {
        let (t0r, t0i) = (rc[2] * c0r - ic[2] * c0i, rc[2] * c0i + ic[2] * c0r);
        let (t1r, t1i) = (rc[3] * c1r - ic[3] * c1i, rc[3] * c1i + ic[3] * c1r);
        let (a0r, a0i, a1r, a1i) = (rc[0], ic[0], rc[1], ic[1]);
        rc[0] = a0r + t0r;
        ic[0] = a0i + t0i;
        rc[2] = a0r - t0r;
        ic[2] = a0i - t0i;
        rc[1] = a1r + t1r;
        ic[1] = a1i + t1i;
        rc[3] = a1r - t1r;
        ic[3] = a1i - t1i;
    }
    #[cfg(target_arch = "x86_64")]
    let avx2 = has_avx2_fma();
    for stage in 2..FFT_LOG2 {
        let half = 1usize << stage;
        let step = half << 1;
        let wr = &tw_re[(half - 1)..(half - 1 + half)];
        let wi = &tw_im[(half - 1)..(half - 1 + half)];
        for (rc, ic) in re.chunks_exact_mut(step).zip(im.chunks_exact_mut(step)) {
            let (are, bre) = rc.split_at_mut(half);
            let (aim, bim) = ic.split_at_mut(half);
            #[cfg(target_arch = "x86_64")]
            if avx2 && half >= 8 {
                // SAFETY: AVX2+FMA verified by `has_avx2_fma()`.
                unsafe { fft_butterfly_block_avx2(are, aim, bre, bim, wr, wi) };
                continue;
            }
            fft_butterfly_block(are, aim, bre, bim, wr, wi);
        }
    }
}

struct ConvolutionState {
    ir_re: Vec<f32>,
    ir_im: Vec<f32>,
    num_partitions: usize,
    ring_re: Vec<f32>,
    ring_im: Vec<f32>,
    ring_head: usize,
    fft_re: Box<[f32; FFT_SIZE]>,
    fft_im: Box<[f32; FFT_SIZE]>,
    layout: Layout,
    late_share: f32,
    /// The last block's spill into this one, unscaled ([`Layout`]).
    spill: Vec<f32>,
}

impl ConvolutionState {
    /// Parses a partitioned frequency-domain IR for mono 1024-sample convolution.
    fn from_desc(desc: &StreamDesc) -> Option<Self> {
        Self::with_overlap(desc, reverb_overlap())
    }

    /// [`Self::from_desc`]; `overlap`: `LARP_AUDIO_REVERB_OVERLAP`. `None` also for a
    /// response with any NaN or infinity (it would poison every block it touches; the
    /// voice then has no reverb).
    fn with_overlap(desc: &StreamDesc, overlap: bool) -> Option<Self> {
        let (kind, frames, channels, ir_floats, ir) = (
            desc.kind,
            desc.frames,
            desc.channels,
            desc.ir_floats,
            desc.ir,
        );
        if kind != CONVOLUTION || channels != 1 || frames != BLOCK_SIZE as u32 || ir.is_null() {
            return None;
        }
        let mut num_partitions = (ir_floats as usize) / FFT_SIZE;
        if num_partitions == 0 {
            return None;
        }
        // SAFETY: `ir` is non-null and the title provides at least `ir_floats` f32 values.
        let ir_slice = unsafe { std::slice::from_raw_parts(ir, num_partitions * FFT_SIZE) };
        if ir_slice[(num_partitions - 1) * FFT_SIZE].to_bits() == IR_SENTINEL {
            num_partitions -= 1;
        }
        if num_partitions == 0 {
            return None;
        }
        let ir_slice = &ir_slice[..num_partitions * FFT_SIZE];
        if ir_slice.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let (found, late_share) = layout(ir_slice, num_partitions);
        let mut ir_re = Vec::with_capacity(num_partitions * HALF_BINS);
        let mut ir_im = Vec::with_capacity(num_partitions * HALF_BINS);
        for p in 0..num_partitions {
            let part = &ir_slice[p * FFT_SIZE..(p + 1) * FFT_SIZE];
            for b in 0..HALF_BINS {
                ir_re.push(part[2 * b]);
                ir_im.push(part[2 * b + 1]);
            }
        }
        Some(Self {
            ir_re,
            ir_im,
            num_partitions,
            ring_re: vec![0.0; num_partitions * HALF_BINS],
            ring_im: vec![0.0; num_partitions * HALF_BINS],
            ring_head: 0,
            fft_re: Box::new([0.0; FFT_SIZE]),
            fft_im: Box::new([0.0; FFT_SIZE]),
            layout: if overlap { found } else { Layout::Second },
            late_share,
            spill: vec![0.0; BLOCK_SIZE],
        })
    }

    fn process(&mut self, input: &[f32], output: &mut [f32], gains: [f32; 2]) {
        // A sample that is not finite is silence: once in the spectra ring
        // it would turn every output sample to NaN for as many blocks as the
        // response has partitions.
        for (d, &s) in self.fft_re[..BLOCK_SIZE]
            .iter_mut()
            .zip(&input[..BLOCK_SIZE])
        {
            *d = if s.is_finite() { s } else { 0.0 };
        }
        self.fft_re[BLOCK_SIZE..].fill(0.0);
        self.fft_im.fill(0.0);

        fft(&mut self.fft_re, &mut self.fft_im, false);

        let head = self.ring_head;
        let head_offset = head * HALF_BINS;
        self.ring_re[head_offset..head_offset + HALF_BINS]
            .copy_from_slice(&self.fft_re[..HALF_BINS]);
        self.ring_im[head_offset..head_offset + HALF_BINS]
            .copy_from_slice(&self.fft_im[..HALF_BINS]);

        #[cfg(target_arch = "x86_64")]
        let used_avx2 = if has_avx2_fma() {
            // SAFETY: AVX2+FMA verified; ring and IR slices are sized `num_partitions * HALF_BINS`.
            unsafe {
                convolve_partitions_soa_avx2(
                    &self.ring_re,
                    &self.ring_im,
                    &self.ir_re,
                    &self.ir_im,
                    head,
                    self.num_partitions,
                    &mut self.fft_re[..HALF_BINS],
                    &mut self.fft_im[..HALF_BINS],
                );
            }
            true
        } else {
            false
        };
        #[cfg(not(target_arch = "x86_64"))]
        let used_avx2 = false;

        if !used_avx2 {
            let split = head_offset + HALF_BINS;
            let (ring_re_first, ring_re_second) = self.ring_re.split_at(split);
            let (ring_im_first, ring_im_second) = self.ring_im.split_at(split);
            let (ir_re_first, ir_re_second) = self.ir_re.split_at(split);
            let (ir_im_first, ir_im_second) = self.ir_im.split_at(split);

            let acc_re = &mut self.fft_re[..HALF_BINS];
            let acc_im = &mut self.fft_im[..HALF_BINS];
            acc_re.fill(0.0);
            acc_im.fill(0.0);
            for (rr, ri, ir, ii) in [
                (ring_re_first, ring_im_first, ir_re_first, ir_im_first),
                (ring_re_second, ring_im_second, ir_re_second, ir_im_second),
            ] {
                for (((xr, xi), ir_p), ii_p) in rr
                    .chunks_exact(HALF_BINS)
                    .rev()
                    .zip(ri.chunks_exact(HALF_BINS).rev())
                    .zip(ir.chunks_exact(HALF_BINS))
                    .zip(ii.chunks_exact(HALF_BINS))
                {
                    for b in 0..HALF_BINS {
                        let (xr, xi, ir_v, ii_v) = (xr[b], xi[b], ir_p[b], ii_p[b]);
                        acc_re[b] += xr * ir_v - xi * ii_v;
                        acc_im[b] += xr * ii_v + xi * ir_v;
                    }
                }
            }
        }

        self.ring_head = if head + 1 == self.num_partitions {
            0
        } else {
            head + 1
        };

        self.fft_re[HALF_BINS] = 0.0;
        self.fft_im[HALF_BINS] = 0.0;
        for b in 1..HALF_BINS {
            self.fft_re[FFT_SIZE - b] = self.fft_re[b];
            self.fft_im[FFT_SIZE - b] = -self.fft_im[b];
        }

        fft(&mut self.fft_re, &mut self.fft_im, true);

        let gain_start = gains[0];
        let gain_step = (gains[1] - gains[0]) / (BLOCK_SIZE as f32);
        let (own, spills) = match self.layout {
            Layout::Late => (BLOCK_SIZE, Some(0)),
            Layout::Early => (0, Some(BLOCK_SIZE)),
            Layout::Second => (BLOCK_SIZE, None),
        };
        for (i, dst) in output[..BLOCK_SIZE].iter_mut().enumerate() {
            let gain = gain_start + gain_step * (i as f32);
            let mut y = self.fft_re[own + i];
            if let Some(at) = spills {
                y += self.spill[i];
                self.spill[i] = self.fft_re[at + i];
            }
            *dst = y * IFFT_SCALE * gain;
        }
        // Still non-finite or far past full scale (a gain or a bad
        // spectrum): this block is silence and the convolution starts
        // again, so the mix never takes a NaN.
        if output[..BLOCK_SIZE].iter().any(|y| !y.is_finite() || y.abs() > LOUDEST) {
            output[..BLOCK_SIZE].fill(0.0);
            self.ring_re.fill(0.0);
            self.ring_im.fill(0.0);
            self.spill.fill(0.0);
        }
    }
}

pub struct Dsp {
    max_streams: u32,
    active: Mutex<u32>,
}

/// What activation describes.
#[repr(C, packed)]
pub struct StreamDesc {
    kind: u32,
    options: u32,
    frames: u32,
    channels: u32,
    ir_floats: u32,
    ir: *const f32,
}

/// The status block a stream's owner polls.
#[repr(C)]
pub struct Status {
    submitted: u32,
    completed: u32,
    reserved: u32,
    result: HRESULT,
}

/// Runtime toggle for offloading mono convolution DSP work onto a dedicated
/// background worker thread (`LARP_ASYNC_DSP=0` runs synchronously).
fn async_dsp_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !matches!(
            std::env::var("LARP_ASYNC_DSP")
                .ok()
                .as_deref()
                .map(str::trim),
            Some("0" | "false" | "off" | "no")
        );
        tracing::info!(async_dsp = on, "audio DSP: execution mode selected");
        on
    })
}

struct AsyncConv {
    conv: Mutex<ConvolutionState>,
    /// Reusable snapshot buffer of the submitted block's input samples (only
    /// written when `pending == 0`, read by the worker while `pending == 1`).
    input_copy: std::cell::UnsafeCell<Box<[f32; BLOCK_SIZE]>>,
    pending: Mutex<bool>,
    done: Condvar,
}

// SAFETY: `input_copy` is strictly serialized by `pending` (producer writes
// only while `pending == false`, worker reads only while `pending == true`),
// and `conv` is behind its own `Mutex`.
unsafe impl Send for AsyncConv {}
unsafe impl Sync for AsyncConv {}

impl AsyncConv {
    fn wait_idle(&self) {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        while *p {
            p = self.done.wait(p).unwrap_or_else(|e| e.into_inner());
        }
    }
}

struct DspJob {
    state: Arc<AsyncConv>,
    output: usize,
    gains: [f32; 2],
    status: usize,
    ticket: u32,
}

struct DspWorker {
    queue: Mutex<VecDeque<DspJob>>,
    cv: Condvar,
}

fn dsp_worker() -> &'static DspWorker {
    static WORKER: OnceLock<DspWorker> = OnceLock::new();
    WORKER.get_or_init(|| {
        let w = DspWorker {
            queue: Mutex::new(VecDeque::with_capacity(16)),
            cv: Condvar::new(),
        };
        let ptr = &w as *const DspWorker as usize;
        // NOTE: leak/OnceLock guarantees static lifetime; spawn after return
        // below using the static reference instead.
        let _ = ptr;
        w
    })
}

fn ensure_dsp_thread() -> &'static DspWorker {
    let worker = dsp_worker();
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("larp-dsp".into())
            .spawn(move || {
                super::placement::console_float_mode();
                // The mixer needs each block back before its next: at a normal thread's priority
                // the reverb came late, or not at all, on a busy CPU.
                #[cfg(windows)]
                super::audio::beside_the_mixer();
                loop {
                    let job = {
                        let mut q = worker.queue.lock().unwrap_or_else(|e| e.into_inner());
                        while q.is_empty() {
                            q = worker.cv.wait(q).unwrap_or_else(|e| e.into_inner());
                        }
                        q.pop_front().unwrap()
                    };
                    {
                        let mut conv = job.state.conv.lock().unwrap_or_else(|e| e.into_inner());
                        // SAFETY: `pending == true` guarantees exclusive read of `input_copy`;
                        // `output` and `status` remain live until `XDspDeactivate` waits for `pending == false`.
                        unsafe {
                            let input = &*job.state.input_copy.get();
                            let output =
                                std::slice::from_raw_parts_mut(job.output as *mut f32, BLOCK_SIZE);
                            conv.process(&input[..], output, job.gains);
                            let status = &mut *(job.status as *mut Status);
                            std::ptr::write_volatile(&mut status.result, S_OK);
                            fence(Ordering::Release);
                            std::ptr::write_volatile(&mut status.completed, job.ticket);
                        }
                    }
                    {
                        let mut p = job.state.pending.lock().unwrap_or_else(|e| e.into_inner());
                        *p = false;
                        job.state.done.notify_all();
                    }
                }
            });
    });
    worker
}

pub struct Stream {
    dsp: *mut Dsp,
    frames: u32,
    channels: u32,
    status: Box<Status>,
    convolution: Option<Arc<AsyncConv>>,
}

/// One block of work.
#[repr(C)]
pub struct Command {
    gains: [f32; 2],
    input: *const f32,
    output: *mut f32,
    reserved: u64,
}

pub extern "system" fn XDspConnectWithMaximumStreamLimit(
    base: *mut c_void,
    base_length: u32,
    ir_seconds: u32,
    max_streams: u32,
    max_channels: u32,
    out: *mut *mut Dsp,
) -> HRESULT {
    if base.is_null()
        || !(0x1_0000..=0x1F40_0000).contains(&base_length)
        || ir_seconds > 0x80
        || max_streams > 0x100
        || max_channels > 2
    {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return E_POINTER;
    }
    tracing::debug!(
        base_length,
        ir_seconds,
        max_streams,
        max_channels,
        "audio DSP: connected"
    );
    let dsp = Box::new(Dsp {
        max_streams,
        active: Mutex::new(0),
    });
    // SAFETY: checked non-null.
    unsafe { out.write(Box::into_raw(dsp)) };
    S_OK
}

pub extern "system" fn XDspDisconnect(dsp: *mut Dsp) -> HRESULT {
    if dsp.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspConnectWithMaximumStreamLimit`; disconnected
    // once, after its streams.
    drop(unsafe { Box::from_raw(dsp) });
    S_OK
}

fn valid(desc: &StreamDesc) -> bool {
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    let shape = if kind == CONVOLUTION {
        (1..=2).contains(&channels)
            && matches!(frames, 0x200 | 0x400)
            && options & NOT_FOR_CONVOLUTION == 0
    } else {
        channels == 1 && matches!(frames, 0x200 | 0x400 | 0x800)
    };
    shape && (options & STEREO_OPTIONS == 0 || channels == 2)
}

pub extern "system" fn XDspActivate(
    dsp: *mut Dsp,
    desc: *const StreamDesc,
    status: *mut *const Status,
    stream: *mut *mut Stream,
) -> HRESULT {
    if status.is_null() || stream.is_null() {
        return E_POINTER;
    }
    if dsp.is_null() || desc.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes its description.
    let desc = unsafe { &*desc };
    if !valid(desc) {
        return E_INVALIDARG;
    }
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    tracing::trace!(
        kind,
        options,
        frames,
        channels,
        "audio DSP stream: activated"
    );
    {
        // SAFETY: a connection from `XDspConnectWithMaximumStreamLimit`.
        let dsp = unsafe { &*dsp };
        let mut active = dsp.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active >= dsp.max_streams {
            return E_OUTOFMEMORY;
        }
        *active += 1;
    }
    let new = Box::new(Stream {
        dsp,
        frames: desc.frames,
        channels: desc.channels,
        status: Box::new(Status {
            submitted: 0,
            completed: 0,
            reserved: 0,
            result: S_OK,
        }),
        convolution: ConvolutionState::from_desc(desc).map(|c| {
            static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if SAID.fetch_add(1, Ordering::Relaxed) < 32 {
                tracing::info!(
                    layout = ?c.layout,
                    late_share = c.late_share,
                    "audio DSP: convolution stream activated (the first 32 are logged; layout: where the response sits, \
                     late_share: its energy in the transform's second half; LARP_AUDIO_REVERB_OVERLAP)"
                );
            }
            Arc::new(AsyncConv {
                conv: Mutex::new(c),
                input_copy: std::cell::UnsafeCell::new(Box::new([0.0f32; BLOCK_SIZE])),
                pending: Mutex::new(false),
                done: Condvar::new(),
            })
        }),
    });
    // SAFETY: checked non-null.
    unsafe {
        status.write(&*new.status);
        stream.write(Box::into_raw(new));
    }
    S_OK
}

pub extern "system" fn XDspDeactivate(stream: *mut Stream) -> HRESULT {
    if stream.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspActivate`; deactivated once.
    let stream = unsafe { Box::from_raw(stream) };
    if let Some(conv) = &stream.convolution {
        conv.wait_idle();
    }
    // SAFETY: the connection outlives its streams.
    let dsp = unsafe { &*stream.dsp };
    *dsp.active.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    S_OK
}

/// Processes one block and publishes completion: mono 1024-sample convolution
/// runs asynchronously on a background worker thread (unless `LARP_ASYNC_DSP=0`);
/// unsupported modes write silence synchronously.
pub extern "system" fn XDspSubmitCommand(
    stream: *mut Stream,
    command: *const Command,
    ticket: *mut u32,
) -> HRESULT {
    if stream.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a stream from `XDspActivate`, the title's command.
    let (stream, command) = unsafe { (&mut *stream, &*command) };
    let status = &mut *stream.status;
    let next = status.submitted.wrapping_add(1);
    if !command.output.is_null()
        && let Some(async_conv) = stream.convolution.as_ref()
        && !command.input.is_null()
    {
        if async_dsp_enabled() {
            async_conv.wait_idle();
            // SAFETY: `pending == false` after `wait_idle`; `command.input` holds
            // `BLOCK_SIZE` f32 samples.
            unsafe {
                let src = std::slice::from_raw_parts(command.input, BLOCK_SIZE);
                (*async_conv.input_copy.get()).copy_from_slice(src);
                std::ptr::write_volatile(&mut status.submitted, next);
            }
            if !ticket.is_null() {
                // SAFETY: optional out parameter.
                unsafe { ticket.write(next) };
            }
            {
                let mut p = async_conv.pending.lock().unwrap_or_else(|e| e.into_inner());
                *p = true;
            }
            let worker = ensure_dsp_thread();
            {
                let mut q = worker.queue.lock().unwrap_or_else(|e| e.into_inner());
                q.push_back(DspJob {
                    state: Arc::clone(async_conv),
                    output: command.output as usize,
                    gains: command.gains,
                    status: status as *mut Status as usize,
                    ticket: next,
                });
            }
            worker.cv.notify_one();
            return S_OK;
        }
        async_conv.wait_idle();
        let mut conv = async_conv.conv.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: mono 1024-sample convolution stream; title provides one
        // `BLOCK_SIZE` input block and one `BLOCK_SIZE` output block.
        let (input, output) = unsafe {
            (
                std::slice::from_raw_parts(command.input, BLOCK_SIZE),
                std::slice::from_raw_parts_mut(command.output, BLOCK_SIZE),
            )
        };
        conv.process(input, output, command.gains);
    } else if !command.output.is_null() {
        let samples = (stream.frames * stream.channels) as usize;
        // SAFETY: the title's output buffer holds one block of the stream.
        unsafe { std::ptr::write_bytes(command.output, 0, samples) };
    }
    // SAFETY: the status block is read by title code on other threads; the
    // release fence ensures output samples are visible before `completed`.
    unsafe {
        std::ptr::write_volatile(&mut status.submitted, next);
        std::ptr::write_volatile(&mut status.result, S_OK);
        fence(Ordering::Release);
        std::ptr::write_volatile(&mut status.completed, next);
    }
    if !ticket.is_null() {
        // SAFETY: optional out parameter.
        unsafe { ticket.write(next) };
    }
    S_OK
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dsp",
        dlls: &["chad.dll"],
        exports: vec![
            hle_export!(XDspConnectWithMaximumStreamLimit),
            hle_export!(XDspDisconnect),
            hle_export!(XDspActivate),
            hle_export!(XDspDeactivate),
            hle_export!(XDspSubmitCommand),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_desc(kind: u32, frames: u32, channels: u32, ir: &[f32]) -> StreamDesc {
        StreamDesc {
            kind,
            options: 0,
            frames,
            channels,
            ir_floats: ir.len() as u32,
            ir: if ir.is_empty() {
                std::ptr::null()
            } else {
                ir.as_ptr()
            },
        }
    }

    #[test]
    fn convolution_bin_scale_and_gain_ramp() {
        let mut ir = vec![0.0f32; FFT_SIZE];
        ir[2 * 4] = 1.0;

        let desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut conv = ConvolutionState::with_overlap(&desc, false).expect("mono 1024 convolution");

        let mut input = vec![0.0f32; BLOCK_SIZE];
        input[0] = 1.0;
        let mut output = vec![0.0f32; BLOCK_SIZE];

        conv.process(&input, &mut output, [0.25, 0.75]);

        for (i, &sample) in output.iter().enumerate() {
            let n = (BLOCK_SIZE + i) as f32;
            let gain = 0.25 + 0.5 * (i as f32 / BLOCK_SIZE as f32);
            let expected = 2.0
                * (2.0 * std::f32::consts::PI * 4.0 * n / FFT_SIZE as f32).cos()
                * IFFT_SCALE
                * gain;
            assert!(
                (sample - expected).abs() < 1e-5,
                "sample {i}: got {sample}, expected {expected}"
            );
        }
    }

    #[test]
    fn ir_sentinel_skips_final_partition() {
        let mut ir = vec![0.0f32; 2 * FFT_SIZE];
        ir[FFT_SIZE] = f32::from_bits(IR_SENTINEL);
        ir[FFT_SIZE + 2 * 4] = 1.0;

        let desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut conv = ConvolutionState::with_overlap(&desc, false).expect("1 valid partition remains");
        assert_eq!(conv.num_partitions, 1);

        let mut impulse = vec![0.0f32; BLOCK_SIZE];
        impulse[0] = 1.0;
        let zeros = vec![0.0f32; BLOCK_SIZE];
        let mut output = vec![1.0f32; BLOCK_SIZE];

        conv.process(&impulse, &mut output, [1.0, 1.0]);
        assert!(output.iter().all(|&s| s.abs() < 1e-6));

        conv.process(&zeros, &mut output, [1.0, 1.0]);
        assert!(output.iter().all(|&s| s.abs() < 1e-6));

        let mut only_sentinel = vec![0.0f32; FFT_SIZE];
        only_sentinel[0] = f32::from_bits(IR_SENTINEL);
        let empty_desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &only_sentinel);
        assert!(ConvolutionState::from_desc(&empty_desc).is_none());
    }

    #[test]
    fn spectrum_ring_delays_by_partition() {
        let mut ir = vec![0.0f32; 2 * FFT_SIZE];
        ir[FFT_SIZE + 2 * 4] = 1.0;

        let desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut conv = ConvolutionState::with_overlap(&desc, false).expect("2-partition convolution");

        let mut impulse = vec![0.0f32; BLOCK_SIZE];
        impulse[0] = 1.0;
        let zeros = vec![0.0f32; BLOCK_SIZE];
        let mut output = vec![0.0f32; BLOCK_SIZE];

        conv.process(&impulse, &mut output, [1.0, 1.0]);
        assert!(output.iter().all(|&s| s.abs() < 1e-6));

        conv.process(&zeros, &mut output, [1.0, 1.0]);
        for (i, &sample) in output.iter().enumerate() {
            let n = (BLOCK_SIZE + i) as f32;
            let expected =
                2.0 * (2.0 * std::f32::consts::PI * 4.0 * n / FFT_SIZE as f32).cos() * IFFT_SCALE;
            assert!(
                (sample - expected).abs() < 1e-5,
                "delayed sample {i}: got {sample}, expected {expected}"
            );
        }

        conv.process(&zeros, &mut output, [1.0, 1.0]);
        assert!(output.iter().all(|&s| s.abs() < 1e-6));
    }

    /// A response of delayed taps (so the output is known) over three partitions, stored with
    /// each partition's taps in the transform's second half (`late`) or its first: the output is
    /// the input convolved with it across block edges (a tap 700 samples in reaches 700 samples
    /// back into the block before). Without the overlap (`LARP_AUDIO_REVERB_OVERLAP=0`) the part reaching
    /// back is missing (#233's crackle with the reverb on). From larp-dilih 1.3.
    fn convolve_taps(late: bool, overlap: bool) -> f32 {
        const B: usize = BLOCK_SIZE;
        let taps = [(3, 1.0), (700, -0.6), (B + 5, 0.5), (2 * B + 1000, 0.25)];
        let spectrum = |at: usize, gain: f64| {
            (0..B).flat_map(move |k| {
                let a = -2.0 * std::f64::consts::PI * (k * at) as f64 / (2 * B) as f64;
                [a.cos() * gain, a.sin() * gain]
            })
        };
        let mut ir = vec![0f64; 3 * 2 * B];
        for &(tap, gain) in &taps {
            let at = tap % B + if late { B } else { 0 };
            for (i, v) in spectrum(at, gain).enumerate() {
                ir[tap / B * 2 * B + i] += v;
            }
        }
        let ir: Vec<f32> = ir.into_iter().map(|v| v as f32).collect();
        let desc = make_desc(CONVOLUTION, B as u32, 1, &ir);
        let mut c = ConvolutionState::with_overlap(&desc, overlap).unwrap();
        let want_layout = match (overlap, late) {
            (false, _) => Layout::Second,
            (true, true) => Layout::Late,
            (true, false) => Layout::Early,
        };
        assert_eq!(c.layout, want_layout);
        let signal: Vec<f32> = (0..5 * B).map(|i| (i as f32 * 0.003).sin() + 0.3 * (i as f32 * 0.071).cos()).collect();
        let mut out = vec![0f32; B];
        let mut worst = 0f32;
        for (j, block) in signal.chunks_exact(B).enumerate() {
            c.process(block, &mut out, [1.0, 1.0]);
            for (i, &got) in out.iter().enumerate() {
                let t = j * B + i;
                let want: f32 = taps.iter().filter(|&&(tap, _)| tap <= t).map(|&(tap, g)| g as f32 * signal[t - tap]).sum();
                worst = worst.max((got - want).abs());
            }
        }
        worst
    }

    #[test]
    fn a_partitioned_response_convolves_across_block_edges() {
        assert!(convolve_taps(true, true) < 2e-3, "late layout");
        assert!(convolve_taps(false, true) < 2e-3, "early layout");
        assert!(convolve_taps(true, false) > 0.1, "without the overlap the part reaching into the block before is dropped");
    }

    #[test]
    fn non_finite_values_never_reach_the_mix() {
        let b = BLOCK_SIZE;
        let mut ir = vec![0f32; 2 * 2 * b];
        ir[0] = 1.0;
        let mut bad = ir.clone();
        bad[5] = f32::NAN;
        assert!(ConvolutionState::with_overlap(&make_desc(CONVOLUTION, b as u32, 1, &bad), true).is_none(), "a NaN response is refused");
        bad[5] = f32::INFINITY;
        assert!(ConvolutionState::with_overlap(&make_desc(CONVOLUTION, b as u32, 1, &bad), true).is_none(), "an infinite response is refused");

        let mut c = ConvolutionState::with_overlap(&make_desc(CONVOLUTION, b as u32, 1, &ir), true).unwrap();
        let mut input = [0.5f32; BLOCK_SIZE];
        input[10] = f32::NAN;
        input[11] = f32::NEG_INFINITY;
        let mut out = vec![0f32; b];
        for _ in 0..4 {
            c.process(&input, &mut out, [1.0, 1.0]);
            assert!(out.iter().all(|y| y.is_finite()), "NaN input stays out of the output");
        }
        c.process(&[0.5; BLOCK_SIZE], &mut out, [f32::INFINITY, f32::INFINITY]);
        assert!(out.iter().all(|&y| y == 0.0), "a non-finite gain mutes the block");
        c.process(&[0.5; BLOCK_SIZE], &mut out, [1.0, 1.0]);
        assert!(out.iter().all(|y| y.is_finite()) && out.iter().any(|&y| y != 0.0), "and the next block plays again");
    }

    #[test]
    fn unsupported_modes_output_silence_and_publish_completion() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        let hr = XDspConnectWithMaximumStreamLimit(
            dsp_mem.as_mut_ptr().cast(),
            dsp_mem.len() as u32,
            1,
            4,
            2,
            &mut dsp,
        );
        assert_eq!(hr, S_OK);
        assert!(!dsp.is_null());

        for (kind, channels) in [(CONVOLUTION, 2), (2, 1)] {
            let desc = make_desc(kind, BLOCK_SIZE as u32, channels, &[]);
            let mut status_ptr = std::ptr::null();
            let mut stream = std::ptr::null_mut();
            assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, &mut stream), S_OK);
            assert!(!status_ptr.is_null());
            assert!(!stream.is_null());

            let samples = BLOCK_SIZE * channels as usize;
            let input = vec![1.0f32; samples];
            let mut output = vec![1.0f32; samples];
            let cmd = Command {
                gains: [1.0, 1.0],
                input: input.as_ptr(),
                output: output.as_mut_ptr(),
                reserved: 0,
            };
            let mut ticket = 0u32;
            assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
            assert_eq!(ticket, 1);
            assert!(output.iter().all(|&s| s == 0.0));

            // SAFETY: `status_ptr` points to the stream's live status block until deactivation.
            let status = unsafe { &*status_ptr };
            assert_eq!(status.submitted, 1);
            assert_eq!(status.completed, 1);
            assert_eq!(status.result, S_OK);

            assert_eq!(XDspDeactivate(stream), S_OK);
        }

        assert_eq!(XDspDisconnect(dsp), S_OK);
    }

    #[test]
    fn fft_roundtrip_and_multi_partition_wrap_match_reference() {
        let mut re = [0.0f32; FFT_SIZE];
        let mut im = [0.0f32; FFT_SIZE];
        let orig_re: [f32; FFT_SIZE] = std::array::from_fn(|i| ((i * 17) as f32 * 0.031).sin());
        let orig_im: [f32; FFT_SIZE] =
            std::array::from_fn(|i| ((i * 11) as f32 * 0.019).cos() * 0.5);
        re.copy_from_slice(&orig_re);
        im.copy_from_slice(&orig_im);

        fft(&mut re, &mut im, false);
        fft(&mut re, &mut im, true);
        let inv_n = 1.0 / (FFT_SIZE as f32);
        for i in 0..FFT_SIZE {
            let err_re = (re[i] * inv_n - orig_re[i]).abs();
            let err_im = (im[i] * inv_n - orig_im[i]).abs();
            assert!(
                err_re < 1e-4 && err_im < 1e-4,
                "roundtrip mismatch at {i}: {err_re}, {err_im}"
            );
        }

        // 3 partitions: process 5 blocks so ring_head wraps completely twice and exercises split_at.
        let partitions = 3usize;
        let ir: Vec<f32> = (0..partitions * FFT_SIZE)
            .map(|i| ((i % 97) as f32 - 48.0) * 0.002)
            .collect();
        let desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut conv = ConvolutionState::with_overlap(&desc, false).expect("3-partition convolution");

        let mut ref_ring_re = vec![0.0f32; partitions * HALF_BINS];
        let mut ref_ring_im = vec![0.0f32; partitions * HALF_BINS];
        for step in 0..5usize {
            let input: Vec<f32> = (0..BLOCK_SIZE)
                .map(|i| (((step * BLOCK_SIZE + i) as f32) * 0.07).sin() * 0.5)
                .collect();
            let mut got = vec![0.0f32; BLOCK_SIZE];
            conv.process(&input, &mut got, [0.5, 1.0]);

            let mut x_re = [0.0f32; FFT_SIZE];
            let mut x_im = [0.0f32; FFT_SIZE];
            x_re[..BLOCK_SIZE].copy_from_slice(&input);
            fft(&mut x_re, &mut x_im, false);
            let head = step % partitions;
            ref_ring_re[head * HALF_BINS..(head + 1) * HALF_BINS]
                .copy_from_slice(&x_re[..HALF_BINS]);
            ref_ring_im[head * HALF_BINS..(head + 1) * HALF_BINS]
                .copy_from_slice(&x_im[..HALF_BINS]);

            x_re.fill(0.0);
            x_im.fill(0.0);
            for k in 0..partitions {
                let slot = (head + partitions - k) % partitions;
                for b in 0..HALF_BINS {
                    let xr = ref_ring_re[slot * HALF_BINS + b];
                    let xi = ref_ring_im[slot * HALF_BINS + b];
                    let ir_re = ir[k * FFT_SIZE + 2 * b];
                    let ir_im = ir[k * FFT_SIZE + 2 * b + 1];
                    x_re[b] += xr * ir_re - xi * ir_im;
                    x_im[b] += xr * ir_im + xi * ir_re;
                }
            }
            for b in 1..HALF_BINS {
                x_re[FFT_SIZE - b] = x_re[b];
                x_im[FFT_SIZE - b] = -x_im[b];
            }
            fft(&mut x_re, &mut x_im, true);
            for i in 0..BLOCK_SIZE {
                let gain = 0.5 + 0.5 * (i as f32 / BLOCK_SIZE as f32);
                let expected = x_re[BLOCK_SIZE + i] * IFFT_SCALE * gain;
                assert!(
                    (got[i] - expected).abs() < 1e-4,
                    "step {step} sample {i}: got {}, expected {expected}",
                    got[i]
                );
            }
        }
    }

    #[test]
    fn non_finite_input_is_silence() {
        let mut ir = vec![0.0f32; 2 * FFT_SIZE];
        ir[2 * 4] = 1.0;
        ir[FFT_SIZE + 2 * 7] = 0.5;
        let desc = make_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut dirty = ConvolutionState::with_overlap(&desc, false).unwrap();
        let mut clean = ConvolutionState::with_overlap(&desc, false).unwrap();

        let mut input = vec![0.0f32; BLOCK_SIZE];
        input[0] = 1.0;
        input[100] = 0.25;
        let mut bad = input.clone();
        bad[7] = f32::NAN;
        bad[8] = f32::INFINITY;
        bad[9] = f32::NEG_INFINITY;
        let zeros = vec![0.0f32; BLOCK_SIZE];
        let (mut a, mut b) = (vec![0.0f32; BLOCK_SIZE], vec![0.0f32; BLOCK_SIZE]);
        // The block itself, then the blocks it stays in (the ring, for the
        // second partition).
        let blocks = [
            (&bad, &input),
            (&zeros, &zeros),
            (&zeros, &zeros),
            (&zeros, &zeros),
        ];
        for (block, (d, c)) in blocks.into_iter().enumerate() {
            dirty.process(d, &mut a, [1.0, 1.0]);
            clean.process(c, &mut b, [1.0, 1.0]);
            assert!(a.iter().all(|s| s.is_finite()), "block {block}: not finite");
            assert_eq!(a, b, "block {block}");
        }
    }
}
