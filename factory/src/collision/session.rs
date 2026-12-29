//! Editable inputs and a read-only cursor on the most recent measurement.

use super::{CASES, Record, Vector};
use crate::pipeline::FrameOpts;

pub(crate) struct Session {
    pub(super) case: usize,
    pub(super) record: Record,
    pub(super) t: f32,
    pub(super) playing: bool,
}

pub(crate) fn case_names() -> String {
    CASES.iter().map(|c| c.0).collect::<Vec<_>>().join(", ")
}

fn triple(v: Vector) -> String {
    format!("{},{},{}", v.x, v.y, v.z)
}

fn vector(flag: &str, value: &str) -> Result<Vector, String> {
    let mut parts = value.split(',');
    let mut v = Vector::ZERO;
    for i in 0..3 {
        v[i] = parts
            .next()
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|x| x.abs() <= 1024.0)
            .ok_or_else(|| format!("{flag} 需要 x,y,z，各分量在 -1024..1024，收到 `{value}`"))?;
    }
    if parts.next().is_some() {
        return Err(format!("{flag} 只接受三个分量，收到 `{value}`"));
    }
    Ok(v)
}

pub(crate) fn parse(args: &[String]) -> Result<(Session, FrameOpts), String> {
    let mut frame = FrameOpts::default();
    let (mut case, mut t) = (0, 0.0);
    let (mut start, mut delta, mut side) = (None, None, None);
    for pair in args.chunks(2) {
        let flag = pair[0].as_str();
        let value = pair
            .get(1)
            .filter(|s| !s.starts_with("--"))
            .ok_or_else(|| format!("选项 `{flag}` 缺少参数"))?;
        match flag {
            "--case" => {
                case = CASES
                    .iter()
                    .position(|c| c.0 == value)
                    .ok_or_else(|| format!("未知场景 `{value}`；可选：{}", case_names()))?
            }
            "--start" => start = Some(vector(flag, value)?),
            "--delta" => {
                let v = vector(flag, value)?;
                if v == Vector::ZERO {
                    return Err("--delta 要求非零位移；本工位不做静态相交查询".into());
                }
                delta = Some(v);
            }
            "--side" => {
                side = Some(
                    value
                        .parse::<f32>()
                        .ok()
                        .filter(|x| (0.0625..=16.0).contains(x))
                        .ok_or("--side 需要 1/16..16 格的边长")?,
                )
            }
            "--at" => {
                t = value
                    .parse::<f32>()
                    .ok()
                    .filter(|x| (0.0..=1.0).contains(x))
                    .ok_or("--at 需要 0..1 的轨迹比例")?
            }
            _ => frame.set(flag, value)?,
        }
    }
    // A preset provides defaults, regardless of where --case appeared.
    let mut sweep = CASES[case].1;
    sweep.start = start.unwrap_or(sweep.start);
    sweep.delta = delta.unwrap_or(sweep.delta);
    sweep.side = side.unwrap_or(sweep.side);
    let record = Record::run(sweep)?;
    Ok((
        Session {
            case,
            record,
            t,
            playing: false,
        },
        frame,
    ))
}

impl Session {
    pub(crate) fn name(&self) -> &'static str {
        CASES[self.case].0
    }

    pub(super) fn replay(&self) -> String {
        let sweep = self.record.sweep;
        format!(
            "mc-factory inspect collision --case {} --start {} --delta {} --side {} --at {}",
            self.name(),
            triple(sweep.start),
            triple(sweep.delta),
            sweep.side,
            self.t
        )
    }

    pub(crate) fn report(&self) -> String {
        let r = &self.record;
        let target = r.target.map_or_else(
            || "empty".into(),
            |b| format!("{} .. {}", triple(b.min), triple(b.max)),
        );
        let actual = r.hit.map_or_else(
            || "clear".into(),
            |hit| {
                format!(
                    "t={:.8} center={} normal={} status={:?}",
                    hit.time_of_impact,
                    triple(r.sweep.center(hit.time_of_impact)),
                    triple(hit.normal2),
                    hit.status
                )
            },
        );
        let reference = r
            .interval
            .map_or_else(|| "clear".into(), |(a, b)| format!("[{a:.8}, {b:.8}]"));
        format!(
            "=== FACTORY INSPECT [collision / {}] ===\n\
                 replay: {}\ntarget: {target}\nendpoints: {} -> {}\n\
                 parry: {actual}\nreference: {reference}\ncomparison: {}\n\
                 probe: t={} center={} {}\n",
            self.name(),
            self.replay(),
            r.at(0.0),
            r.at(1.0),
            if r.agrees() { "agree" } else { "MISMATCH" },
            self.t,
            triple(r.sweep.center(self.t)),
            r.at(self.t)
        )
    }
}

pub(crate) fn check() -> Result<(), String> {
    for (case, &(name, sweep, expected)) in CASES.iter().enumerate() {
        let record = Record::run(sweep).map_err(|e| format!("{name}: {e}"))?;
        if record.interval.map(|r| r.0) != expected || !record.agrees() {
            let session = Session {
                case,
                record,
                t: 0.0,
                playing: false,
            };
            return Err(format!(
                "{name}: 预期 {expected:?}，对照失败\n{}",
                session.report()
            ));
        }
        let result = record.hit.map_or_else(
            || "clear".into(),
            |hit| {
                format!(
                    "t={:.8} center={}",
                    hit.time_of_impact,
                    triple(sweep.center(hit.time_of_impact))
                )
            },
        );
        println!("PASS {name:8} {result}");
    }
    Ok(())
}
