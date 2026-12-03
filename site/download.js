// Points the download buttons straight at the latest installer and shows its version.
// If the GitHub API is unavailable, the buttons keep linking to the releases page.
(async () => {
  try {
    const res = await fetch("https://api.github.com/repos/actus7/buscaultra/releases/latest");
    if (!res.ok) return;
    const release = await res.json();
    const asset = release.assets.find((a) => a.name.endsWith("_x64-setup.exe"));
    if (!asset) return;
    document.querySelectorAll("[data-download]").forEach((a) => { a.href = asset.browser_download_url; });
    const pt = document.documentElement.lang.startsWith("pt");
    const mb = (asset.size / 1048576).toFixed(1).replace(".", pt ? "," : ".");
    const label = document.querySelector("[data-version]");
    if (label) label.textContent = pt
      ? `Versão ${release.tag_name.replace(/^v/, "")} · instalador 64 bits · ${mb} MB · atualiza sozinho`
      : `Version ${release.tag_name.replace(/^v/, "")} · 64-bit installer · ${mb} MB · updates itself`;
  } catch {
    // Offline or rate-limited: the static links still work.
  }
})();
