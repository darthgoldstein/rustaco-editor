// Waits until the static server of a runner answers, which takes longer on a busy machine.

const http = require('node:http');

const answers = (port) => new Promise((resolve) => {
  const request = http.get({ port, path: '/package.json' }, (response) => {
    response.resume();
    resolve(true);
  });
  request.on('error', () => resolve(false));
});

exports.serverReady = async (port) => {
  for (let i = 0; i < 200; i++) {
    if (await answers(port)) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error(`no server at port ${port}`);
};
