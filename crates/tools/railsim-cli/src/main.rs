//! railsim-cli：画面を使わずにプロジェクトを読み込み・計算・シミュレーションし、結果を JSON で出す（T-008）。
//!
//! ```text
//! railsim-cli new  fixtures/freight/mini.krf --name ミニ --seed 1 --created-at 1798761600000
//! railsim-cli info fixtures/freight/mini.krf
//! railsim-cli run  fixtures/freight/mini.krf --json [--steps 1000]
//! railsim-cli elev --lon 138.7274 --lat 35.3606      # 国土地理院の標高タイルから標高を読む（要インターネット）
//! ```
//!
//! `run` は入力ファイルを変更しない（一時コピーを開く）。出力には時刻など実行ごとに変わる値を含めない。
//! 終了コード：0 成功、2 入力エラー（開けない・形式違い）、1 その他。
//!
//! trace: T-008

use clap::{Parser, Subcommand};
use rail_core::id::StableId;
use rail_core::rng::SeedTree;
use rail_store::{NewProject, Store};
use rand_core::RngCore;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "railsim-cli", version, about = "創造貨物鉄路のヘッドレス実行")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 新しいプロジェクトを作る（--created-at と --seed を与えれば同じファイル内容になる）
    New {
        path: PathBuf,
        #[arg(long)]
        name: String,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// 作成時刻（UNIX ミリ秒）。省略時は現在時刻
        #[arg(long)]
        created_at: Option<i64>,
    },
    /// プロジェクトの概要を表示する
    Info { path: PathBuf },
    /// 指定した地点の標高を国土地理院の標高タイルから読む（T-101 の実データ確認用。通信は国土地理院のみ）
    Elev {
        #[arg(long, allow_hyphen_values = true)]
        lon: f64,
        #[arg(long, allow_hyphen_values = true)]
        lat: f64,
    },
    /// 読み込み・計算・シミュレーションを行い、結果を出力する
    Run {
        path: PathBuf,
        /// JSON で出力する
        #[arg(long)]
        json: bool,
        /// シミュレーションの刻み数（M1 では乱数系列の検査のみ）
        #[arg(long, default_value_t = 1000)]
        steps: u64,
    },
}

#[derive(Debug)]
enum CliError {
    Input(String),
    Other(String),
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let r = match cli.cmd {
        Cmd::New {
            path,
            name,
            seed,
            created_at,
        } => cmd_new(&path, name, seed, created_at),
        Cmd::Info { path } => cmd_run(&path, true, 0, true),
        Cmd::Elev { lon, lat } => cmd_elev(lon, lat),
        Cmd::Run { path, json, steps } => cmd_run(&path, json, steps, false),
    };
    match r {
        Ok(out) => {
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(CliError::Input(m)) => {
            eprintln!("エラー: {m}");
            ExitCode::from(2)
        }
        Err(CliError::Other(m)) => {
            eprintln!("エラー: {m}");
            ExitCode::from(1)
        }
    }
}

fn cmd_new(path: &Path, name: String, seed: u64, created_at: Option<i64>) -> Result<String, CliError> {
    let now = created_at.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    });
    let mut rng = SeedTree::new(seed).derive("project-uuid");
    let uuid = StableId::v7_from_rng(now.max(0) as u64, &mut rng).to_string();
    let s = Store::create(
        path,
        freight_world::freight_profile(),
        NewProject {
            uuid,
            name,
            seed,
            now_ms: now,
        },
    )
    .map_err(|e| CliError::Input(e.to_domain().to_string()))?;
    s.close().map_err(|e| CliError::Other(e.to_string()))?;
    Ok(format!("作成しました: {}", path.display()))
}

fn cmd_elev(lon: f64, lat: f64) -> Result<String, CliError> {
    use rail_terrain::TerrainProvider;
    let client = std::sync::Arc::new(rail_net::NetClient::gsi(env!("CARGO_PKG_VERSION")));
    let terrain = rail_terrain::GsiTerrain::new(Box::new(rail_terrain::NetTileSource::new(client)));
    let p = rail_core::geo::LonLat::new(lon, lat);
    let h = terrain
        .elevation_at(p)
        .map_err(|e| CliError::Input(e.to_domain().to_string()))?;
    let out = serde_json::json!({
        "lon": lon,
        "lat": lat,
        "elev_m": h.map(|v| (v * 100.0).round() / 100.0),
        "provider": terrain.id(),
        "attribution": terrain.attribution().text,
    });
    serde_json::to_string_pretty(&out).map_err(|e| CliError::Other(e.to_string()))
}

fn cmd_run(path: &Path, json: bool, steps: u64, info_only: bool) -> Result<String, CliError> {
    // 入力を変更しないよう一時コピーを開く（旧版ファイルの移行もコピー側で行う）
    let tmp = tempfile::tempdir().map_err(|e| CliError::Other(e.to_string()))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("krf");
    let copy = tmp.path().join(format!("input.{ext}"));
    std::fs::copy(path, &copy).map_err(|e| CliError::Input(format!("{}: {e}", path.display())))?;
    let (s, rep) = Store::open(&copy, freight_world::freight_profile(), 0, Some(tmp.path()))
        .map_err(|e| CliError::Input(e.to_domain().to_string()))?;
    let meta = s.meta().map_err(|e| CliError::Other(e.to_string()))?;
    let versions = s.schema_versions().map_err(|e| CliError::Other(e.to_string()))?;
    let content_hash = s.content_hash().map_err(|e| CliError::Other(e.to_string()))?;

    let mut out = serde_json::json!({
        "tool": "railsim-cli",
        "output_format": 1,
        "product": meta.product,
        "schema_versions": versions.iter().map(|(c, v)| (c.clone(), serde_json::json!(v))).collect::<serde_json::Map<_, _>>(),
        "migrated_on_load": rep.migrated.iter().map(|(c, a, b)| serde_json::json!({"component": c, "from": a, "to": b})).collect::<Vec<_>>(),
        "project": { "uuid": meta.uuid, "name": meta.name, "seed": meta.seed, "created_at": meta.created_at },
        "content_hash": content_hash,
    });

    if !info_only {
        // M1：シミュレーションエンジンはまだ無いので、シードからの乱数系列が再現することだけを出す。
        // M7（T-701, FT-701）で実際のシミュレーション結果に置き換える。
        let mut rng = SeedTree::new(meta.seed).derive("sim");
        let mut h = Sha256::new();
        for _ in 0..steps {
            h.update(rng.next_u64().to_le_bytes());
        }
        out["sim"] = serde_json::json!({ "engine": "m1-placeholder", "steps": steps, "rng_digest": hex::encode(h.finalize()) });
    }
    drop(s);

    if json {
        serde_json::to_string_pretty(&out).map_err(|e| CliError::Other(e.to_string()))
    } else {
        Ok(format!(
            "製品: {}\nプロジェクト: {}（seed {}）\n版: {}\n内容ハッシュ: {}",
            out["product"].as_str().unwrap_or("?"),
            out["project"]["name"].as_str().unwrap_or("?"),
            out["project"]["seed"],
            versions
                .iter()
                .map(|(c, v)| format!("{c} v{v}"))
                .collect::<Vec<_>>()
                .join(", "),
            out["content_hash"].as_str().unwrap_or("?"),
        ))
    }
}
