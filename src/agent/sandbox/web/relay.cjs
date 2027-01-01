// Only inside a Linux network namespace. The single Unix socket leads to
// the public-web broker, never a host port or a general-purpose network.
const net = require('node:net')
function start() {
  return new Promise((resolve, reject) => {
    const server = net.createServer((client) => {
      const upstream = net.connect('/gateway/proxy.sock')
      const close = () => {
        client.destroy()
        upstream.destroy()
      }
      client.once('error', close).once('close', close)
      upstream.once('error', close).once('close', close)
      client.pipe(upstream).pipe(client)
    })
    server.maxConnections = 32
    server.once('error', reject)
    server.listen(0, '127.0.0.1', () => {
      server.unref()
      resolve('http://127.0.0.1:' + server.address().port)
      if (require.main === module) server.ref()
    })
  })
}
if (require.main === module) start().then((url) => console.log(url))
module.exports = { start }
