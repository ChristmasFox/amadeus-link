package main

import (
	"fmt"
	"os"
	"strings"
	"testing"
	"time"
)

// A full set of optional sensors must still pass the host relay and Alloy
// sample limits. All data in this test is synthetic.
func TestCompleteScrape(t *testing.T) {
	var c cache
	now := time.Unix(1800000000, 0)
	metricSet := func(keys string) values {
		data := values{}
		for _, k := range strings.Fields(keys) {
			data[k] = 3.25
		}
		return data
	}
	hardware := metricSet("cpu_busy_percent cpu_busiest_percent memory_total_bytes memory_available_bytes memory_used_bytes gpu_temperature_celsius gpu_fan_rpm gpu_memory_used_bytes gpu_memory_total_bytes gpu_busy_percent gpu_power_watts collector_build collector_uptime_seconds collector_cpu_percent collector_working_set_bytes")
	hardware["collector_build"] = buildNumber
	c.publish("hardware", now, hardware)
	c.publish("network", now, metricSet("network_receive_bps network_send_bps network_discards_total network_errors_total"))
	for _, key := range []string{"gateway", "internet"} {
		var w pingWindow
		for i := 0; i < 29; i++ {
			w.record(key, float64(i), true)
		}
		c.publish(key, now, w.record(key, 10, true))
	}
	sensors := metricSet("amd_log_state amd_log_timestamp_seconds cpu_temperature_celsius gpu_hotspot_celsius sensor_gpu_celsius sensor_gpu_busy_percent sensor_gpu_fan_rpm sensor_gpu_memory_total_bytes sensor_gpu_memory_used_bytes")
	for _, v := range amdColumns {
		sensors[v.metric] = 4
	}
	c.publish("sensors", now, sensors)
	summary := values{"present_fps": 200, "present_low_fps": 200, "present_frame_time_ms": 5, "present_frame_p99_ms": 5}
	summary["present_state"] = 2
	summary["present_cpu_percent"] = 0.01
	summary["present_working_set_bytes"] = 123456
	thermal, ok := parseThermal([]byte("2 58.25 0.01 12000000 45.2\n"))
	if !ok {
		t.Fatal(thermal)
	}
	pkt, ok := parseDesktop([]byte("{\"PID\":53902,\"Data\":{\"adlx_state\":1,\"adlx_result\":1,\"adlx_fps\":199,\"adlx_gpu_memory_temperature_celsius\":70,\"adlx_gpu_hotspot_celsius\":74,\"adlx_gpu_board_watts\":180,\"adlx_gpu_fan_rpm\":1300,\"desktop_cpu_percent\":0.03,\"desktop_working_set_bytes\":13000000}}"))
	if !ok {
		t.Fatal("invalid desktop packet")
	}
	local := inputs{desktop: sample{now, pkt.Data}, pid: pkt.PID, game: 1, session: 1, thermal: sample{now, thermal}}
	in := local.read(now)
	for k, v := range summary {
		in.data[k] = v
	}
	var last lastFrames
	last.annotate(now, in)
	c.publish("frames", now, in.data)
	payload := c.snapshot(now)
	count := strings.Count(payload, "\n")
	if count > 80 || len(payload) > 32768 || count < 60 {
		t.Fatalf("invalid size %d %d", count, len(payload))
	}
	seen := map[string]bool{}
	for _, line := range strings.Split(strings.TrimSpace(payload), "\n") {
		metric, _, ok := strings.Cut(line, " ")
		if !ok || seen[metric] || !strings.HasPrefix(metric, "ibm5100_") {
			t.Fatal(line)
		}
		seen[metric] = true
	}
	for _, v := range []string{"private-game", "53902", "6AAAAD34", "source=\"frames\"", "source=\"local\"", "tslgame", "PUBG", ".exe", "paused_"} {
		if strings.Contains(payload, v) {
			t.Fatal(v)
		}
	}
	t.Logf("%d lines, %d bytes", count, len(payload))
	if os.Getenv("ANO_SYNTHETIC_STDOUT") == "1" {
		fmt.Print(payload)
	}
	local.pid, local.game = 0, 0
	delete(pkt.Data, "adlx_fps")
	at := now.Add(2 * time.Second)
	in = local.read(at)
	last.annotate(at, in)
	c.publish("frames", at, in.data)
	paused := c.snapshot(at)
	if strings.Count(paused, "\n") > 80 || len(paused) > 32768 || !strings.Contains(paused, "ibm5100_paused_game_id 1\n") ||
		!strings.Contains(paused, "ibm5100_paused_fps 200\n") || strings.Contains(paused, "ibm5100_present_fps") || strings.Contains(paused, "ibm5100_game_id") {
		t.Fatal(paused)
	}
	if os.Getenv("ANO_SYNTHETIC_STDOUT") == "paused" {
		fmt.Print(paused)
	}
	if c.snapshot(at.Add(time.Second*9)) != "" {
		t.Fatal("stale payload")
	}
}
