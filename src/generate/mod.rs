//! Seeded generators (#29): models made from a few parameters and a seed, so that a
//! seed gives one model and a range of seeds a family of variants.

pub(crate) mod tree;

use crate::voxel::VoxelModel;
use tree::{Grown, TooLarge, TreeSpec};

/// A tree made by `tree NAME palette=P seed=S` (#29): a voxel model, grown from its
/// parameters and seed. The model itself is in [`Document::models`](crate::Document::models)
/// under the same name; [`Document::variants`](crate::Document::variants) grows it
/// from other seeds.
#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub(crate) name: String,
    pub(crate) seed: u64,
    pub(crate) spec: TreeSpec,
    pub(crate) tips: Vec<[f32; 3]>,
    pub(crate) palette: usize,
    pub(crate) unit: f32,
    pub(crate) keys: Vec<char>,
}

impl Tree {
    /// The tree's name, which its voxel model shares.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// The seed its model is grown from.
    pub fn seed(&self) -> u64 {
        self.seed
    }
    /// The tips of its last branch level (the trunk's top when it has no branches),
    /// where its leaves are: `count^levels` points in voxels from the model's back,
    /// left, bottom corner, `[x, y, z]`.
    pub fn tips(&self) -> &[[f32; 3]] {
        &self.tips
    }

    /// The tree grown from `seed`, as a voxel model named `name`, within `max_side`
    /// voxels a side and `max_voxels` voxels.
    pub(crate) fn grow(
        &self,
        name: String,
        seed: u64,
        max_side: u32,
        max_voxels: u64,
    ) -> Result<(VoxelModel, Vec<[f32; 3]>), TooLarge> {
        let Grown {
            size,
            cells,
            origin,
            tips,
        } = tree::grow(&self.spec, seed, max_side, max_voxels)?;
        Ok((
            VoxelModel {
                name,
                size,
                palette: self.palette,
                origin,
                unit: self.unit,
                cells,
                keys: self.keys.clone(),
            },
            tips,
        ))
    }
}
