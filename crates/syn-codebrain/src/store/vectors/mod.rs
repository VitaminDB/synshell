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

    pub fn get(&self, id: &str) -> Option<&[f32]> {
        let &slot = self.id_to_slot.get(id)?;
        let start = slot * self.dim;
        self.data.get(start..start + self.dim)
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
        self.search_where(query, top_k, |_| true)
    }

    pub fn search_where(&self, query: &[f32], top_k: usize, keep: impl Fn(&str) -> bool + Sync) -> Vec<(String, f32)> {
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
            .filter(|(idx, _)| keep(&self.ids[*idx]))
            .map(|(idx, v)| (idx, dot(v, &q)))
            .collect();
        scores.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        scores.into_iter().take(top_k).map(|(i, s)| (self.ids[i].clone(), s)).collect()
    }

    pub fn similarity(&self, a: &str, b: &str) -> Option<f32> {
        Some(dot(self.get(a)?, self.get(b)?))
    }

    pub fn merge(&mut self, other: &VectorIndex) {
        for (slot, id) in other.ids.iter().enumerate() {
            let start = slot * other.dim;
            self.upsert(id.clone(), &other.data[start..start + other.dim]);
        }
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

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s0 = 0.0_f32;
    let mut s1 = 0.0_f32;
    let mut s2 = 0.0_f32;
    let mut s3 = 0.0_f32;
    let mut s4 = 0.0_f32;
    let mut s5 = 0.0_f32;
    let mut s6 = 0.0_f32;
    let mut s7 = 0.0_f32;
    let chunks_a = a.chunks_exact(8);
    let chunks_b = b.chunks_exact(8);
    let rem_a = chunks_a.remainder();
    let rem_b = chunks_b.remainder();
    for (ca, cb) in chunks_a.zip(chunks_b) {
        s0 += ca[0] * cb[0];
        s1 += ca[1] * cb[1];
        s2 += ca[2] * cb[2];
        s3 += ca[3] * cb[3];
        s4 += ca[4] * cb[4];
        s5 += ca[5] * cb[5];
        s6 += ca[6] * cb[6];
        s7 += ca[7] * cb[7];
    }
    let mut sum = ((s0 + s1) + (s2 + s3)) + ((s4 + s5) + (s6 + s7));
    for (x, y) in rem_a.iter().zip(rem_b.iter()) {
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
