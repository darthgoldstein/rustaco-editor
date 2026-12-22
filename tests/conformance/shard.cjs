// `SHARD=i/n` takes every n-th case from the i-th on, for `all.cjs`, which runs the parts of a suite next to each other.
const [part, parts] = (process.env.SHARD || '0/1').split('/').map(Number);

/** The cases of this part. */
exports.shard = (cases) => cases.filter((_, i) => i % parts === part);
