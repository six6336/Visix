//! (From Vilocity a29dc515, GPL-3.0-or-later.) Textures of our own that a DLSS evaluation reads, each with
//! the view table of the compute pass that writes them. A list holds its
//! lease until it retires, so a frame still in flight never has its
//! textures written by the next one.
use std::sync::{Arc, Mutex};
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};

/// A texture's size and format.
pub(super) type Plane = ([u32; 2], DXGI_FORMAT);

pub(super) struct Lease {
    planes: Vec<Plane>,
    pub(super) heap: ID3D12DescriptorHeap,
    pub(super) textures: Vec<ID3D12Resource>,
}

/// The leases of one kind, made and given out by [`take`].
pub(super) type Pool = Mutex<Vec<Arc<Lease>>>;

/// Where the textures rest between passes: where DLSS reads them.
pub(super) const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

/// A free lease of `planes` with a table of `views`, else a new one; none
/// when six are still in flight. Leases of other planes go once idle.
pub(super) fn take(pool: &Pool, device: &ID3D12Device, planes: &[Plane], views: u32) -> Option<Arc<Lease>> {
    if planes.iter().any(|(size, _)| size.contains(&0)) {
        return None;
    }
    let mut pool = pool.lock().unwrap_or_else(|e| e.into_inner());
    pool.retain(|l| l.planes == planes || Arc::strong_count(l) > 1);
    if let Some(free) = pool.iter().find(|l| l.planes == planes && Arc::strong_count(l) == 1) {
        return Some(free.clone());
    }
    if pool.len() >= 6 {
        return None;
    }
    let made = Arc::new(make(device, planes, views).map_err(|e| tracing::warn!(%e, "DLSS input textures")).ok()?);
    pool.push(made.clone());
    Some(made)
}

fn make(device: &ID3D12Device, planes: &[Plane], views: u32) -> windows::core::Result<Lease> {
    let props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    // SAFETY: single-sample textures and a small shader-visible table on one device.
    unsafe {
        let heap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: views,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })?;
        let mut textures = Vec::with_capacity(planes.len());
        for &(size, format) in planes {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: size[0].into(),
                Height: size[1],
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            let mut made: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, REST, None, &mut made)?;
            textures.push(made.ok_or_else(windows::core::Error::empty)?);
        }
        Ok(Lease { planes: planes.to_vec(), heap, textures })
    }
}

impl Lease {
    /// The CPU handle of view `index` in the table.
    pub(super) fn slot(&self, device: &ID3D12Device, index: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        // SAFETY: plain queries of a live heap and device.
        unsafe {
            let stride = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            let start = self.heap.GetCPUDescriptorHandleForHeapStart();
            D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start.ptr + (stride * index) as usize }
        }
    }

    /// Records `program` over `groups` with `constants`, its table this
    /// lease's, the textures written in between.
    pub(super) fn run(&self, list: &ID3D12GraphicsCommandList, program: &Program, constants: &[u32], groups: [u32; 2]) {
        let write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let moves = |from, to| self.textures.iter().map(|t| crate::host::transition(t, from, to)).collect::<Vec<_>>();
        // SAFETY: an open list; the lease and its textures are held by the list until it retires.
        unsafe {
            list.ResourceBarrier(&moves(REST, write));
            list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            list.SetComputeRootSignature(&program.0);
            list.SetPipelineState(&program.1);
            list.SetComputeRoot32BitConstants(0, constants.len() as u32, constants.as_ptr().cast(), 0);
            list.SetComputeRootDescriptorTable(1, self.heap.GetGPUDescriptorHandleForHeapStart());
            list.Dispatch(groups[0].div_ceil(8), groups[1].div_ceil(8), 1);
            list.ResourceBarrier(&moves(write, REST));
        }
    }
}

/// A compute pass: its root signature and pipeline.
pub(super) type Program = (ID3D12RootSignature, ID3D12PipelineState);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "needs a D3D12 adapter"]
    fn a_lease_is_given_again_only_once_free() {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: typed device output.
        unsafe { D3D12CreateDevice(None, windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0, &mut device) }
            .unwrap();
        let device = device.unwrap();
        let pool = Pool::new(Vec::new());
        let planes = [([64, 32], DXGI_FORMAT_R8_UNORM)];
        assert!(take(&pool, &device, &[([0, 32], DXGI_FORMAT_R8_UNORM)], 1).is_none());
        let a = take(&pool, &device, &planes, 3).unwrap();
        let b = take(&pool, &device, &planes, 3).unwrap();
        assert!(!Arc::ptr_eq(&a, &b), "a lease in flight is not given twice");
        let heap = a.heap.clone();
        drop(a);
        assert_eq!(take(&pool, &device, &planes, 3).unwrap().heap, heap);
    }
}
