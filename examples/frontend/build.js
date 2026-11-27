const fs = require("fs");
fs.mkdirSync("dist", { recursive: true });
fs.writeFileSync("dist/index.html", "<!doctype html><title>sample</title><p>ok</p>\n");
console.log("frontend production build wrote dist/index.html");
