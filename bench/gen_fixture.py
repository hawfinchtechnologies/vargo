#!/usr/bin/env python3
"""Generates a realistic 16-crate Rust workspace fixture for benchmarking."""

from pathlib import Path
import shutil

ROOT = Path("/home/kirocrew/workplace/Test/OSS/compiler/fixture-ws")

# 16 crates arranged in a 5-layer DAG with heavy generic monomorphization.
CRATES = [
    ("core_types", []),
    ("fast_hash", []),
    ("arena_mem", []),
    ("bit_ops", []),
    ("codec_bin", ["core_types", "bit_ops"]),
    ("text_fmt", ["core_types", "fast_hash"]),
    ("graph_ds", ["core_types", "arena_mem"]),
    ("query_ast", ["core_types", "text_fmt"]),
    ("parser_sql", ["query_ast", "text_fmt", "bit_ops"]),
    ("planner_opt", ["query_ast", "graph_ds", "fast_hash"]),
    ("storage_log", ["codec_bin", "arena_mem", "fast_hash"]),
    ("net_proto", ["codec_bin", "bit_ops", "text_fmt"]),
    ("exec_engine", ["planner_opt", "storage_log", "parser_sql"]),
    ("rpc_server", ["net_proto", "codec_bin", "graph_ds"]),
    ("telemetry_hub", ["text_fmt", "storage_log", "net_proto"]),
    ("bench_app", ["exec_engine", "rpc_server", "telemetry_hub"]),
]


def gen_lib_rs(name: str, deps: list[str], idx: int) -> str:
    dep_calls = []
    for d in deps:
        dep_calls.append(f"    acc = acc.wrapping_add({d}::checksum(seed ^ {idx * 17 + 3}));")
    dep_block = "\n".join(dep_calls) if dep_calls else "    acc ^= seed.wrapping_mul(0x9e3779b97f4a7c15);"

    # Generate realistic generic pipelines, BTreeMap/HashMap ops, and trait dispatch
    # so rustc does substantial monomorphization, LLVM IR generation, and linking.
    extra_fns = []
    for k in range(18):
        extra_fns.append(
            f"""
pub fn stage_{k}<T: Transform + Clone>(items: &[T], salt: u64) -> u64 {{
    let mut map: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut hash_idx: HashMap<String, u64> = HashMap::new();
    for (i, item) in items.iter().enumerate() {{
        let v = item.fold(salt.wrapping_add(i as u64 + {k}));
        let bucket = v % 31;
        map.entry(bucket).or_default().push(v);
        hash_idx.insert(format!("{name}_{k}_{{i}}_{{bucket}}"), v);
    }}
    let mut total = hash_idx.values().fold(0u64, |a, &b| a.wrapping_add(b));
    for (bk, vals) in &map {{
        for &v in vals {{
            total = total.rotate_left((bk % 13) as u32) ^ v.wrapping_mul(0x517cc1b727220a95);
        }}
    }}
    total
}}"""
        )

    return f"""use std::collections::{{BTreeMap, HashMap}};

pub trait Transform {{
    fn fold(&self, salt: u64) -> u64;
}}

#[derive(Clone, Debug)]
pub struct Record<K, V> {{
    pub key: K,
    pub val: V,
    pub tag: u32,
}}

impl Transform for Record<u64, u64> {{
    fn fold(&self, salt: u64) -> u64 {{
        self.key.wrapping_mul(31) ^ self.val.wrapping_add(salt) ^ (self.tag as u64)
    }}
}}

impl Transform for Record<String, i64> {{
    fn fold(&self, salt: u64) -> u64 {{
        let mut h = salt ^ (self.val as u64);
        for b in self.key.as_bytes() {{
            h = h.wrapping_mul(16777619) ^ (*b as u64);
        }}
        h ^ (self.tag as u64)
    }}
}}

impl Transform for Record<u32, f64> {{
    fn fold(&self, salt: u64) -> u64 {{
        (self.key as u64) ^ self.val.to_bits() ^ salt.rotate_left(7)
    }}
}}
{"".join(extra_fns)}

pub fn checksum(seed: u64) -> u64 {{
    let mut acc = seed ^ {idx + 1}u64;
{dep_block}
    let a = [
        Record {{ key: acc, val: seed.wrapping_add(1), tag: 1 }},
        Record {{ key: acc ^ 7, val: seed.wrapping_add(2), tag: 2 }},
    ];
    let b = [
        Record {{ key: "{name}".to_string(), val: (acc & 0xffff) as i64, tag: 3 }},
        Record {{ key: "item".to_string(), val: (seed & 0xffff) as i64, tag: 4 }},
    ];
    let c = [
        Record {{ key: (acc as u32), val: (seed as f64) * 0.25 + 1.5, tag: 5 }},
    ];
    acc ^= stage_0(&a, seed) ^ stage_1(&b, acc) ^ stage_2(&c, seed);
    acc ^= stage_3(&a, acc) ^ stage_4(&b, seed) ^ stage_5(&c, acc);
    acc ^= stage_6(&a, seed) ^ stage_7(&b, acc) ^ stage_8(&c, seed);
    acc ^= stage_9(&a, acc) ^ stage_10(&b, seed) ^ stage_11(&c, acc);
    acc ^= stage_12(&a, seed) ^ stage_13(&b, acc) ^ stage_14(&c, seed);
    acc ^= stage_15(&a, acc) ^ stage_16(&b, seed) ^ stage_17(&c, acc);
    acc
}}
"""


def gen_main_rs(deps: list[str]) -> str:
    calls = "\n".join(
        f"    total ^= {d}::checksum(0x1234_5678_9abc_def0 ^ {i + 1});"
        for i, d in enumerate(deps)
    )
    return f"""fn main() {{
    let mut total: u64 = 0xcbf29ce484222325;
{calls}
    println!("fixture_checksum={{:016x}}", total);
}}
"""


def gen_bench_rs(crate_name: str, seed: int) -> str:
    return f"""use std::hint::black_box;
use std::time::Instant;

fn main() {{
    let iters: u64 = 40;
    let t0 = Instant::now();
    let mut acc: u64 = 0;
    for i in 0..iters {{
        acc ^= {crate_name}::checksum(black_box({seed}u64.wrapping_add(i)));
    }}
    let elapsed_us = t0.elapsed().as_micros();
    println!("bench_{crate_name}: iters={{iters}} elapsed_us={{elapsed_us}} acc={{acc:016x}}");
}}
"""


def main() -> None:
    if ROOT.exists():
        shutil.rmtree(ROOT)
    (ROOT / "crates").mkdir(parents=True)

    members = ",\n".join(f'    "crates/{name}"' for name, _ in CRATES)
    (ROOT / "Cargo.toml").write_text(
        f'[workspace]\nresolver = "2"\nmembers = [\n{members}\n]\n'
    )

    bench_crates = {"exec_engine", "rpc_server", "telemetry_hub"}
    for idx, (name, deps) in enumerate(CRATES):
        cdir = ROOT / "crates" / name
        (cdir / "src").mkdir(parents=True)
        dep_lines = "\n".join(f'{d} = {{ path = "../{d}" }}' for d in deps)
        bench_toml = ""
        if name in bench_crates:
            bench_toml = (
                f'\n[lib]\nbench = false\n\n[[bench]]\nname = "{name}_bench"\nharness = false\n'
            )
            (cdir / "benches").mkdir(parents=True)
            (cdir / "benches" / f"{name}_bench.rs").write_text(
                gen_bench_rs(name, 0x1000 + idx * 97)
            )
        elif name != "bench_app":
            bench_toml = "\n[lib]\nbench = false\n"
        else:
            bench_toml = "\n[[bin]]\nname = \"bench_app\"\nbench = false\n"

        (cdir / "Cargo.toml").write_text(
            f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n{bench_toml}\n[dependencies]\n{dep_lines}\n'
        )
        if name == "bench_app":
            (cdir / "src" / "main.rs").write_text(gen_main_rs(deps))
        else:
            (cdir / "src" / "lib.rs").write_text(gen_lib_rs(name, deps, idx))

    print(f"Generated {len(CRATES)}-crate workspace (with 3 cargo bench targets) at {ROOT}")


if __name__ == "__main__":
    main()
