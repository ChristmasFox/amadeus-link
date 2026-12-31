#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(any(windows, test))]
mod booster;
#[cfg(test)]
mod contract;
#[cfg(any(windows, test))]
mod control;
#[cfg(any(windows, test))]
mod games;
#[cfg(any(windows, test))]
mod health;
#[cfg(any(windows, test))]
mod link;
#[cfg(windows)]
mod panel;
#[cfg(any(windows, test))]
mod update;
use amadeus_collector::frames;
#[cfg(windows)]
mod https;
#[cfg(windows)]
mod identity;
#[cfg(windows)]
use amadeus_collector::live;
#[cfg(any(windows, test))]
mod protocol;
#[cfg(any(windows, test))]
mod shutdown;
#[cfg(any(windows, test))]
mod thermal;
#[cfg(any(windows, test))]
use amadeus_collector::Metrics;
#[cfg(any(windows, test))]
mod sample;
#[cfg(windows)]
mod windows;

fn main() -> std::io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => probe(),
        #[cfg(windows)]
        [flag, action, app, stamp] if flag == "--leigod-once" => {
            std::process::exit(booster::once(action, app, stamp).unwrap_or(1))
        }
        #[cfg(windows)]
        [mode] if mode == "--ibm-stream" => stream_hardware(),
        #[cfg(windows)]
        [mode] if mode == "--preview" => app::preview(),
        #[cfg(windows)]
        [mode]
            if matches!(
                mode.as_str(),
                "--installed" | "--background" | "--manage" | "--stop" | "--reset"
            ) =>
        {
            app::execute(mode)
        }
        [mode, id] if mode == "--replay" => {
            let pid = id
                .parse::<u32>()
                .ok()
                .filter(|&n| n != 0)
                .ok_or_else(|| std::io::Error::other("expected PID"))?;
            let metrics = frames::replay(std::io::stdin().lock(), pid)?;
            if metrics.is_empty() {
                return Err(std::io::Error::other("no frames"));
            }
            for (key, value) in metrics {
                println!("{key} {value}");
            }
            Ok(())
        }
        _ => Err(std::io::Error::other(
            "usage: amadeus-collector [--replay PID]",
        )),
    }
}

#[cfg(windows)]
fn probe() -> std::io::Result<()> {
    use std::{io::Write, thread, time::Duration};
    let mut sampler = windows::Sampler::new();
    let helper = thermal::helper::Helper::start().ok();
    sampler.read();
    let mut out = std::io::stdout().lock();
    for _ in 0..5 {
        thread::sleep(Duration::from_secs(2));
        let mut metrics = sampler.read();
        if let Some(helper) = &helper {
            helper.sample(&mut metrics)
        }
        if !metrics.contains_key("cpu_busy_percent") || !metrics.contains_key("memory_total_bytes")
        {
            return Err(std::io::Error::other("missing hardware counters"));
        }
        for (key, value) in metrics {
            writeln!(out, "{key} {value}")?;
        }
        writeln!(out)?;
        out.flush()?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn probe() -> std::io::Result<()> {
    eprintln!("Requires Windows x64");
    std::process::exit(1)
}

#[cfg(windows)]
fn stream_hardware() -> std::io::Result<()> {
    use std::{io::Write, thread, time::Duration};
    let mut sampler = windows::Sampler::new();
    let mut out = std::io::stdout().lock();
    let mut misses = 0;
    sampler.hardware();
    loop {
        thread::sleep(Duration::from_secs(1));
        let metrics = sampler.hardware();
        if !metrics.contains_key("cpu_busy_percent") || !metrics.contains_key("memory_total_bytes")
        {
            return Err(std::io::Error::other("missing hardware counters"));
        }
        serde_json::to_writer(&mut out, &metrics)?;
        writeln!(out)?;
        out.flush()?;
        if metrics.contains_key("gpu_busy_percent") {
            misses = 0
        } else {
            misses += 1
        }
        if misses >= 30 {
            sampler = windows::Sampler::new();
            sampler.hardware();
            misses = 0;
        }
    }
}
