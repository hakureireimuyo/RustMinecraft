//! 控制台指令：解析文本并给出可执行动作。
//!
//! 文本渲染只有 ASCII 字模，所以指令反馈也保持 ASCII（大写更好读）。

use crate::render::{DAY_CYCLE_SECONDS, time_at_elevation};

pub const HELP: &str = "/TIME SET DAY|NOON|SUNSET|NIGHT|MIDNIGHT|SUNRISE|SECONDS
/TIME ADD SECONDS  /TIME FREEZE ON|OFF  /TIME QUERY
/INSPECT  /SETBLOCK 0 100 0 FURNACE[FACING=EAST]
/GIVE SAND 2  /GIVE JUNGLE_LOG 1  /BAG  /DISCARD SLOT COUNT
RIGHT CLICK FURNACE   LEFT MOVE ONE   RIGHT MOVE STACK";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Help,
    Inspect,
    Bag,
    Give(mc_simulation::Stack),
    Discard { index: usize, count: u8 },
    SetBlock([i32; 3], crate::world::block::StateId),
    TimeSet(f32),
    TimeAdd(f32),
    TimeFreeze(bool),
    TimeQuery,
}

pub fn parse(input: &str) -> Result<Command, String> {
    let text = input.trim().trim_start_matches('/');
    let parts: Vec<&str> = text.split_whitespace().collect();
    let Some(name) = parts.first() else {
        return Err("TYPE A COMMAND, FOR EXAMPLE /TIME SET DAY".into());
    };
    match name.to_ascii_lowercase().as_str() {
        "inspect" if parts.len() == 1 => Ok(Command::Inspect),
        "bag" if parts.len() == 1 => Ok(Command::Bag),
        "give" => {
            let [_, item, count] = parts.as_slice() else {
                return Err("USAGE: /GIVE SAND 2 OR /GIVE JUNGLE_LOG 1".into());
            };
            let item = mc_simulation::Item::from_name(&item.to_ascii_lowercase())
                .ok_or("USE SAND, JUNGLE_LOG OR GLASS")?;
            Ok(Command::Give(mc_simulation::Stack::new(
                item,
                quantity(count)?,
            )?))
        }
        "discard" => {
            let [_, slot, count] = parts.as_slice() else {
                return Err("USAGE: /DISCARD SLOT COUNT".into());
            };
            let slot = slot
                .parse::<usize>()
                .ok()
                .filter(|s| (1..=9).contains(s))
                .ok_or("BAG SLOT MUST BE 1 TO 9")?;
            Ok(Command::Discard {
                index: slot - 1,
                count: quantity(count)?,
            })
        }
        "help" => Ok(Command::Help),
        "time" => parse_time(&parts[1..]),
        "setblock" => {
            let [_, x, y, z, block] = parts.as_slice() else {
                return Err("USAGE: /SETBLOCK X Y Z BLOCK".into());
            };
            let coord = |s: &str| s.parse::<i32>().map_err(|_| "INVALID COORDINATE");
            let id = crate::world::block::StateId::from_command(&block.to_ascii_lowercase())
                .ok_or("UNKNOWN BLOCK OR STATE")?;
            Ok(Command::SetBlock([coord(x)?, coord(y)?, coord(z)?], id))
        }
        other => Err(format!("UNKNOWN COMMAND: {}", other.to_ascii_uppercase())),
    }
}

fn quantity(text: &str) -> Result<u8, String> {
    text.parse()
        .ok()
        .filter(|n| (1..=mc_simulation::Item::LIMIT).contains(n))
        .ok_or_else(|| "COUNT MUST BE 1 TO 64".into())
}

fn parse_time(args: &[&str]) -> Result<Command, String> {
    let Some(subcommand) = args.first() else {
        return Err("USAGE: /TIME SET|ADD|FREEZE|QUERY".into());
    };
    match subcommand.to_ascii_lowercase().as_str() {
        "set" | "add" => {
            let value = args
                .get(1)
                .ok_or_else(|| format!("USAGE: /TIME {}", subcommand.to_ascii_uppercase()))?;
            let seconds = time_value(value)?;
            Ok(if subcommand.eq_ignore_ascii_case("add") {
                Command::TimeAdd(seconds)
            } else {
                Command::TimeSet(seconds)
            })
        }
        "freeze" => {
            let frozen = match args.get(1).map(|value| value.to_ascii_lowercase()) {
                None => true,
                Some(value) if value == "on" => true,
                Some(value) if value == "off" => false,
                _ => return Err("USAGE: /TIME FREEZE [ON|OFF]".into()),
            };
            Ok(Command::TimeFreeze(frozen))
        }
        "query" => Ok(Command::TimeQuery),
        other => Err(format!(
            "UNKNOWN TIME SUBCOMMAND: {}",
            other.to_ascii_uppercase()
        )),
    }
}

/// 时间别名与太阳高度角对应：0 秒是日出，sunset/sunrise 是高度角 0°。
pub fn time_value(text: &str) -> Result<f32, String> {
    let seconds = match text.to_ascii_lowercase().as_str() {
        // 0 秒是日出；day 表示一天开始（与 sunrise 相同）。
        "day" | "sunrise" => time_at_elevation(0.0, true),
        "noon" => time_at_elevation(90.0, true),
        "sunset" => time_at_elevation(0.0, false),
        // 天文曙暮光结束、真正入夜。
        "night" => time_at_elevation(-18.0, false),
        "midnight" => time_at_elevation(-90.0, true),
        other => other.parse::<f32>().map_err(|_| {
            format!(
                "BAD TIME: {text} (USE DAY/NOON/SUNSET/NIGHT/MIDNIGHT/SUNRISE OR 0..{DAY_CYCLE_SECONDS:.0} SECONDS)"
            )
        })?,
    };
    if !seconds.is_finite() || !(0.0..DAY_CYCLE_SECONDS).contains(&seconds) {
        return Err(format!(
            "TIME MUST BE 0..{DAY_CYCLE_SECONDS:.0} SECONDS: {text}"
        ));
    }
    Ok(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finite_items_use_bounded_counts_and_one_based_slots() {
        assert_eq!(parse("/bag"), Ok(Command::Bag));
        assert_eq!(
            parse("/GIVE JUNGLE_LOG 64"),
            Ok(Command::Give(
                mc_simulation::Stack::new(mc_simulation::Item::JungleLog, 64).unwrap()
            ))
        );
        assert_eq!(
            parse("/discard 9 2"),
            Ok(Command::Discard { index: 8, count: 2 })
        );
        for bad in [
            "/give sand 0",
            "/give sand 65",
            "/give air 1",
            "/give sand 1 extra",
            "/give sand",
            "/bag more",
            "/discard 0 1",
            "/discard 10 1",
            "/discard 1 0",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_absolute_block_edit() {
        use crate::world::block::{FURNACE, Facing, StateId};
        assert_eq!(parse("/inspect"), Ok(Command::Inspect));
        assert!(parse("/inspect extra").is_err());
        let furnace = StateId::default_for(FURNACE).unwrap();
        assert_eq!(
            parse("/setblock -1 20 3 FURNACE[FACING=EAST]"),
            Ok(Command::SetBlock(
                [-1, 20, 3],
                furnace.with_facing(Facing::East).unwrap()
            ))
        );
        assert!(parse("/setblock 0 100 0 furnace[facing=up]").is_err());
        assert!(parse("/setblock 0 100 0 torch[lit=true,mount=east]").is_ok());
        assert!(parse("/setblock 0 100 0 torch[lit=false,mount=ceiling]").is_err());
        assert_eq!(
            parse("/setblock -1 20 3 STONE"),
            Ok(Command::SetBlock(
                [-1, 20, 3],
                crate::world::block::StateId::default_for(crate::world::block::STONE).unwrap()
            ))
        );
        assert!(parse("/setblock 1 2 3 missing").is_err());
        assert!(parse("/setblock 1 2 3 air extra").is_err());
    }

    #[test]
    fn parses_time_aliases_and_numeric_seconds() {
        assert_eq!(parse("/time set day"), Ok(Command::TimeSet(0.0)));
        assert_eq!(
            parse("/time set noon"),
            Ok(Command::TimeSet(time_at_elevation(90.0, true)))
        );
        assert_eq!(
            parse("TIME SET SUNSET"),
            Ok(Command::TimeSet(time_at_elevation(0.0, false)))
        );
        assert_eq!(
            parse("/time set sunrise"),
            Ok(Command::TimeSet(time_at_elevation(0.0, true)))
        );
        assert_eq!(
            parse("/time set midnight"),
            Ok(Command::TimeSet(time_at_elevation(-90.0, true)))
        );
        assert_eq!(
            parse("/time set night"),
            Ok(Command::TimeSet(time_at_elevation(-18.0, false)))
        );
        assert_eq!(parse("/time set 300"), Ok(Command::TimeSet(300.0)));
        assert_eq!(parse("/time add 12.5"), Ok(Command::TimeAdd(12.5)));
        assert_eq!(parse("/time freeze"), Ok(Command::TimeFreeze(true)));
        assert_eq!(parse("/time freeze off"), Ok(Command::TimeFreeze(false)));
        assert_eq!(parse("/time query"), Ok(Command::TimeQuery));
        assert_eq!(parse("/help"), Ok(Command::Help));
    }

    #[test]
    fn rejects_unknown_commands_and_out_of_range_time() {
        assert!(parse("").is_err());
        assert!(parse("/fly").unwrap_err().contains("UNKNOWN COMMAND"));
        assert!(parse("/time set 86400").is_err());
        assert!(parse("/time set -1").is_err());
        assert!(parse("/time set dusk").is_err());
        assert!(parse("/time freeze maybe").is_err());
        assert!(parse("/time").is_err());
        assert!(parse("/time set").is_err());
    }
}
