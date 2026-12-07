// Inspect counts in the explicitly supplied synthetic SQLite file, read-only.
const {DatabaseSync}=require("node:sqlite");
const db=new DatabaseSync(process.argv[2],{readOnly:true});
try {
  console.log(JSON.stringify(db.prepare(
    "SELECT count(*) AS total, sum(k='style' AND v='quiet') AS quiet, sum(k='style' AND v='warm') AS warm FROM facts"
  ).get()));
} finally { db.close(); }
