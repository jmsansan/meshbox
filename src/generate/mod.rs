//! Seeded generators: models made from a few parameters and a seed, so that a seed
//! gives one model and a range of seeds a family of variants. Trees (#29) and bushes
//! (#30) grow voxel models; rocks (#30) are a primitive, and `rock` a model of one.

pub(crate) mod bush;
pub(crate) mod rock;
pub(crate) mod tree;

use crate::voxel::{VoxelModel, VoxelWind};
use bush::BushSpec;
use tree::{Grown, TooLarge, TreeSpec};

/// A model made by a generator from a seed: a `tree` or a `bush`, voxel models in
/// [`Document::models`](crate::Document::models), or a `rock`, a model of primitives
/// in [`Document::shape_models`](crate::Document::shape_models), under the same name.
/// [`Document::variants`](crate::Document::variants) makes it from other seeds.
#[derive(Clone, Debug, PartialEq)]
pub struct Generated {
    pub(crate) name: String,
    pub(crate) seed: u64,
    pub(crate) spec: Spec,
    pub(crate) tips: Vec<[f32; 3]>,
    pub(crate) palette: usize,
    pub(crate) unit: f32,
    pub(crate) keys: Vec<char>,
    /// `ao=on` (#36).
    pub(crate) ao: bool,
    /// The wind of its leaves (#36).
    pub(crate) wind: Option<VoxelWind>,
}

/// A grown voxel model and its tips, or why it could not be grown.
pub(crate) type Growth = Result<(VoxelModel, Vec<[f32; 3]>), TooLarge>;

/// What a generator makes, with its parameters.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Spec {
    Tree(TreeSpec),
    Bush(BushSpec),
    /// A model of rocks: its rocks are seeded from its seed on.
    Rock,
}

impl Generated {
    /// The model's name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// The seed it is made from.
    pub fn seed(&self) -> u64 {
        self.seed
    }
    /// Its generator: `"tree"`, `"bush"` or `"rock"`.
    pub fn kind(&self) -> &'static str {
        match self.spec {
            Spec::Tree(_) => "tree",
            Spec::Bush(_) => "bush",
            Spec::Rock => "rock",
        }
    }
    /// Its kind with a capital, to begin a message.
    pub(crate) fn noun(&self) -> &'static str {
        match self.spec {
            Spec::Tree(_) => "Tree",
            Spec::Bush(_) => "Bush",
            Spec::Rock => "Rock",
        }
    }
    /// For a tree, the tips of its last branch level (the trunk's top when it has no
    /// branches), where its leaves are: `count^levels` points in voxels from the
    /// model's back, left, bottom corner, `[x, y, z]`. Empty for any other.
    pub fn tips(&self) -> &[[f32; 3]] {
        &self.tips
    }

    /// The voxel model grown from `seed`, named `name`, within `max_side` voxels a side
    /// and `max_voxels` voxels; `None` for a rock, which is not voxels.
    pub(crate) fn grow(
        &self,
        name: String,
        seed: u64,
        max_side: u32,
        max_voxels: u64,
    ) -> Option<Growth> {
        let grown = match &self.spec {
            Spec::Tree(spec) => tree::grow(spec, seed, max_side, max_voxels),
            Spec::Bush(spec) => bush::grow(spec, seed, max_side, max_voxels),
            Spec::Rock => return None,
        };
        Some(grown.map(
            |Grown {
                 size,
                 cells,
                 origin,
                 tips,
             }| {
                (
                    VoxelModel {
                        name,
                        size,
                        palette: self.palette,
                        origin,
                        unit: self.unit,
                        cells,
                        keys: self.keys.clone(),
                        ao: self.ao,
                        wind: self.wind.clone(),
                    },
                    tips,
                )
            },
        ))
    }
}
