(async () => {
  const key = require("fs")
    .readFileSync(process.env.STEAM_API_KEY_FILE, "utf8")
    .trim();
  let last = 0;
  const games = {};
  for (let i = 0; i < 20; i++) {
    const url = new URL(
      "https://api.steampowered.com/IStoreService/GetAppList/v1/",
    );
    url.search = new URLSearchParams({
      key,
      include_games: "true",
      include_dlc: "false",
      include_software: "false",
      include_videos: "false",
      include_hardware: "false",
      max_results: "50000",
      last_appid: String(last),
    });
    const r = await fetch(url, {
      redirect: "error",
      signal: AbortSignal.timeout(40000),
    });
    if (!r.ok) throw Error("" + r.status);
    const { response } = await r.json();
    for (const { appid, name } of response.apps)
      if (
        Number.isInteger(appid) &&
        appid > 0 &&
        appid < 10000000 &&
        name &&
        name.length <= 128 &&
        !/[\x00-\x1f]/.test(name)
      )
        games[appid] = name;
    console.error("batch", response.apps.length, response.have_more_results);
    if (!response.have_more_results) {
      console.log(JSON.stringify(games));
      return;
    }
    if (!(response.last_appid > last)) throw Error("cursor");
    last = response.last_appid;
  }
})().catch((e) => {
  console.error(e.name, /^\d{3}$/.test(e.message) ? e.message : "failed");
  process.exitCode = 1;
});
