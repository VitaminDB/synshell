use std::collections::HashMap;

use rayon::prelude::*;

pub struct VectorIndex {
    dim: usize,
    ids: Vec<String>,
    id_to_slot: HashMap<String, usize>,
    data: Vec<f32>,
}

impl VectorIndex {
    pub fn new(dim: usize) -> Self {
        Self {
            dim,
            ids: Vec::new(),
            id_to_slot: HashMap::new(),
            data: Vec::new(),
        }
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn upsert(&mut self, id: String, vec: &[f32]) {
        if vec.is_empty() {
            return;
        }
        if self.dim == 0 {
            self.dim = vec.len();
        }
        if vec.len() != self.dim {
            return;
        }
        let mut norm_v = vec.to_vec();
        l2_normalize(&mut norm_v);
        if let Some(&slot) = self.id_to_slot.get(&id) {
            let start = slot * self.dim;
            self.data[start..start + self.dim].copy_from_slice(&norm_v);
            return;
        }
        let slot = self.ids.len();
        self.id_to_slot.insert(id.clone(), slot);
        self.ids.push(id);
        self.data.extend_from_slice(&norm_v);
    }

    pub fn remove(&mut self, id: &str) {
        let Some(slot) = self.id_to_slot.remove(id) else {
            return;
        };
        let last = self.ids.len() - 1;
        if slot != last {
            let moved_id = self.ids[last].clone();
            self.ids[slot] = moved_id.clone();
            self.id_to_slot.insert(moved_id, slot);
            let src = last * self.dim;
            let dst = slot * self.dim;
            for i in 0..self.dim {
                self.data[dst + i] = self.data[src + i];
            }
        }
        self.ids.pop();
        self.data.truncate(self.ids.len() * self.dim);
    }

    pub fn search(&self, query: &[f32], top_k: usize) -> Vec<(String, f32)> {
        if self.ids.is_empty() || self.dim == 0 || query.len() != self.dim {
            return Vec::new();
        }
        let mut q = query.to_vec();
        l2_normalize(&mut q);
        let dim = self.dim;
        let mut scores: Vec<(usize, f32)> = self
            .data
            .par_chunks_exact(dim)
            .enumerate()
            .map(|(idx, v)| (idx, dot(v, &q)))
            .collect();
        scores.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        scores
            .into_iter()
            .take(top_k)
            .map(|(i, s)| (self.ids[i].clone(), s))
            .collect()
    }
}

pub fn vec_to_blob(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

pub fn blob_to_vec(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = 0.0_f32;
    for (x, y) in a.iter().zip(b.iter()) {
        sum += x * y;
    }
    sum
}

fn l2_normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-12 {
        let inv = 1.0 / norm;
        for x in v.iter_mut() {
            *x *= inv;
        }
    }
}
