// Cloudflare Pages runs this on every push that changes the site. Publishing a release is no push, so
// without Wrangler the new firmware appears only after the next one, or a retry in the dashboard.
// A deployment replaces the whole site, so it has to bring back the firmware of every stable release.
// Any failure stops the build, and Cloudflare keeps serving the previous version.
import { createHash } from "node:crypto";
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";

const releasesUrl = "https://api.github.com/repos/m4rcelpl/watra/releases?per_page=100";
const root = new URL("../", import.meta.url);
const site = new URL("dist/site/", root);

async function get(url) {
    for (let attempt = 1; ; attempt++) {
        try {
            const response = await fetch(url, { headers: { "User-Agent": "site-build" } });
            if (!response.ok) throw new Error(`${response.status} from ${url}`);
            return Buffer.from(await response.arrayBuffer());
        } catch (error) {
            if (attempt === 5) throw error;
            await new Promise((done) => setTimeout(done, 1000 * 2 ** attempt));
        }
    }
}

const stable = [];
for (let page = 1; ; page++) {
    const batch = JSON.parse(await get(`${releasesUrl}&page=${page}`));
    for (const release of batch) {
        const number = /^release-([1-9][0-9]*)$/.exec(release.tag_name)?.[1];
        if (number && !release.draft && !release.prerelease) stable.push({ number, assets: release.assets });
    }
    if (batch.length < 100) break;
}
// Oldest first, so that the newest release of each board writes its "latest" file last.
stable.sort((a, b) => a.number - b.number);

rmSync(site, { recursive: true, force: true });
cpSync(new URL("landing/", root), site, { recursive: true });

const downloads = new Map();
const latest = new Map();
for (const { number, assets } of stable) {
    for (const asset of assets) downloads.set(asset.name, { number, size: asset.size });
    const sums = assets.find((asset) => asset.name === "SHA256SUMS");
    if (!sums) throw new Error(`release-${number} has no SHA256SUMS`);
    const expected = new Map();
    for (const line of (await get(sums.browser_download_url)).toString().trim().split("\n")) {
        const [hash, name] = line.split(/\s+/);
        expected.set(name.replace(/^\*?(\.\/)?/, ""), hash);
    }
    const packages = assets.filter((asset) => asset.name.endsWith(".watra"));
    if (packages.length === 0) throw new Error(`release-${number} has no firmware`);
    for (const { name, browser_download_url } of packages) {
        const board = /^([a-z0-9-]+)-([0-9]+)\.watra$/.exec(name);
        if (board?.[2] !== number) throw new Error(`Unexpected file ${name} in release-${number}`);
        const bytes = await get(browser_download_url);
        if (createHash("sha256").update(bytes).digest("hex") !== expected.get(name)) {
            throw new Error(`${name} does not match SHA256SUMS`);
        }
        latest.set(board[1], number);
        const folder = new URL(`firmware/${board[1]}/`, site);
        mkdirSync(folder, { recursive: true });
        writeFileSync(new URL(`${number}.watra`, folder), bytes);
        // The signed header alone is enough for a controller to see whether there is an update.
        writeFileSync(new URL("latest", folder), bytes.subarray(0, 128));
    }
}

// A release can cover just one board. Keep each installer paired with its own update.
const boards = readFileSync(new URL("firmware/boards.txt", root), "utf8").trim().split("\n");
for (const en of [false, true]) {
    const format = new Intl.NumberFormat(en ? "en" : "pl", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
    function download(name, label) {
        const asset = downloads.get(name);
        if (!asset) return "";
        const size = asset.size >= 1_000_000 ? format.format(asset.size / 1_000_000) + " MB"
            : format.format(asset.size / 1_000) + " kB";
        return `<a href="https://github.com/m4rcelpl/watra/releases/download/release-${asset.number}/${name}"><span>${label}<small>${size}</small></span> <svg aria-hidden="true" class="icon" viewBox="0 0 24 24"><path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/></svg></a>`;
    }

    const page = new URL(en ? "en/index.html" : "index.html", site);
    const files = [
        download("Watra-Flash-Windows.exe", "Windows"),
        download("Watra-Flash-macOS.zip", "macOS"),
        download("Watra-Flash-Linux", "Linux"),
    ].join("");
    if (!files) continue;
    const rows = [`<h3>Watra Flash</h3><div class="files">${files}</div>`, "<h3>Firmware</h3>"];
    for (const line of boards) {
        const [id, ...model] = line.trim().split(/\s+/);
        const version = latest.get(id);
        if (!version) continue;
        const install = download(`${id}-${version}.elf`, en ? "Install .elf" : "Instalacja .elf");
        const update = download(`${id}-${version}.watra`, en ? "Update .watra" : "Aktualizacja .watra");
        rows.push(`<div class="release"><h4>${model.join(" ")} <span>${en ? "Version" : "Wersja"} ${version}</span></h4>
<div class="files">${install}${update}</div></div>`);
    }
    const html = readFileSync(page, "utf8");
    writeFileSync(page, html.replace(/<!-- downloads -->[^]*?<!-- \/downloads -->/, rows.join("\n")));
}
console.log(`Site ready with ${stable.length} stable firmware release(s)`);
