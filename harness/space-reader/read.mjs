// Reads a space anyone may read with atproto's own reader
// (@atproto/lex-space), signed in as nobody, as an app would, and prints
// what it makes out as JSON: `writers`, each account the space lists and
// whether it is a writer (`repoWrite`) or out of the set (`repoRemoved`),
// and `records`, the URI of each record in the space.
//
//   node harness/space-reader/read.mjs <PLC directory> <space URI>

import { DidResolverCommon } from '@atproto-labs/did-resolver';
import { l } from '@atproto/lex';
import { SpaceReader } from '@atproto/lex-space';

const [plcDirectoryUrl, space] = process.argv.slice(2);
const kind = space.split('/')[2];
const didResolver = new DidResolverCommon({ plcDirectoryUrl, allowHttp: true });
const reader = SpaceReader.openSpace(l.space('any', kind, []), space, { didResolver });

const writers = {};
for await (const { repo, $type } of reader.writers()) writers[repo] = $type.split('#')[1];
const records = [];
for await (const r of reader.allRecords())
  records.push(`${space}/${r.repo}/${r.collection}/${r.rkey}`);
console.log(JSON.stringify({ writers, records: records.sort() }));
