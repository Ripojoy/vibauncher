const fs = require('fs');
for (const p of process.argv.slice(2)) {
  const b = fs.readFileSync(p);
  console.log(p, 'len=' + b.length, 'head=' + JSON.stringify(b.slice(0, 16)));
}
