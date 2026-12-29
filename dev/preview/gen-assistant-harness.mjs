// 由 ui/assistant.html 生成开发预览页（改完助手窗后重跑一次即可，产物不入库）
// 用法：node dev/preview/gen-assistant-harness.mjs
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const src = path.join(here, "..", "..", "ui", "assistant.html");
let html = fs.readFileSync(src, "utf8");

html = html
  .replace(/href="css\//g, 'href="../../ui/css/')
  .replace(/src="js\//g, 'src="../../ui/js/')
  .replace(
    "</head>",
    `  <style>
      /* 预览底色：真窗口是透明底 + 圆角，这里垫一层好判断描边 */
      html { background: #26272b; }
      html[data-theme="porcelain"] { background: #dfe3ea; }
      html[data-theme="aurora"] { background: #1a2233; }
    </style>
  </head>`
  )
  // 假桥必须在 ns.js 之前（ns.js 在加载时抓 window.__TAURI__）
  .replace('<script src="../../ui/js/core/ns.js"></script>', '<script src="./assistant-fake.js"></script>\n    <script src="../../ui/js/core/ns.js"></script>')
  .replace(
    "</body>",
    `  <script>
      /* 开发钩子：?tab=todos|memory 直接切页签 */
      (function () {
        var t = new URLSearchParams(location.search).get("tab");
        if (!t) return;
        setTimeout(function () {
          var b = document.querySelector('.ast-tab[data-tab="' + t + '"]');
          if (b) b.click();
        }, 120);
      })();
    </script>
  </body>`
  );

const out = path.join(here, "_assistant_win.html");
fs.writeFileSync(out, html, "utf8");
console.log("wrote", out);
