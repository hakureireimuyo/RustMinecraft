pub fn pairs(args: &[String]) -> Result<Vec<(&str, &str)>, String> {
    if !args.len().is_multiple_of(2) {
        return Err(format!(
            "实验选项必须成对出现 `--选项 值`；剩余参数：{}",
            args.last().map(String::as_str).unwrap_or("")
        ));
    }
    args.chunks_exact(2)
        .map(|pair| {
            if pair[0].starts_with("--") {
                Ok((pair[0].as_str(), pair[1].as_str()))
            } else {
                Err(format!("实验选项必须以 `--` 开头，收到 `{}`", pair[0]))
            }
        })
        .collect()
}

pub fn finite(flag: &str, value: &str) -> Result<f32, String> {
    let parsed = value
        .parse::<f32>()
        .map_err(|_| format!("`{flag}` 需要有限数字，收到 `{value}`"))?;
    if parsed.is_finite() {
        Ok(parsed)
    } else {
        Err(format!("`{flag}` 需要有限数字，收到 `{value}`"))
    }
}

pub fn u32_value(flag: &str, value: &str) -> Result<u32, String> {
    value
        .parse::<u32>()
        .map_err(|_| format!("`{flag}` 需要 u32 整数，收到 `{value}`"))
}

pub fn ranged_f32(flag: &str, value: &str, low: f32, high: f32) -> Result<f32, String> {
    let parsed = finite(flag, value)?;
    if (low..=high).contains(&parsed) {
        Ok(parsed)
    } else {
        Err(format!("`{flag}` 需要在 {low}..={high} 内，收到 `{value}`"))
    }
}

pub fn target(value: &str) -> Result<[f32; 3], String> {
    let parts: Vec<_> = value.split(',').collect();
    if parts.len() != 3 {
        return Err(format!(
            "`--target` 需要 x,y,z，例如 0,40,0；收到 `{value}`"
        ));
    }
    let parsed = parts
        .iter()
        .map(|part| finite("--target", part.trim()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok([parsed[0], parsed[1], parsed[2]])
}

pub fn apply_camera(
    camera: &mut crate::camera::OrbitCamera,
    yaw: Option<f32>,
    pitch: Option<f32>,
    distance: Option<f32>,
    fov: Option<f32>,
    target: Option<[f32; 3]>,
) {
    camera.yaw = yaw.unwrap_or(camera.yaw).rem_euclid(360.0);
    camera.pitch = pitch.unwrap_or(camera.pitch).clamp(-85.0, 85.0);
    camera.distance = distance.unwrap_or(camera.distance).clamp(0.1, 10_000.0);
    camera.fov_y = fov.unwrap_or(camera.fov_y).clamp(10.0, 140.0);
    if let Some(target) = target {
        camera.target = glam::Vec3::from_array(target);
    }
}
