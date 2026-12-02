// A Cloudflare Email Worker that hands every message routed to it to Coinroost, byte for byte
// (POST /api/v1/mail). Route the household's address to this Worker in Email Routing, then forward the bank's
// mail to that address from any mailbox.
//
// Settings: COINROOST_URL (a variable, the app's address) and the secrets MAIL_TOKEN (made with
// `coinroost-server token add <email> --name <label> --mail-only`) and, when the app sits behind Cloudflare
// Access, ACCESS_CLIENT_ID and ACCESS_CLIENT_SECRET of a service token allowed on /api/v1/mail only.
//
// Coinroost refusing the message (a 4xx) rejects it for good, so the sender gets a bounce. Coinroost out of reach or
// failing (a 5xx, a network error) is rethrown: Email Routing answers a temporary 4xx and the sender retries.
export default {
  async email(message, env) {
    const raw = await new Response(message.raw).arrayBuffer();
    const headers = {
      "Content-Type": "message/rfc822",
      Authorization: `Bearer ${env.MAIL_TOKEN}`,
    };
    if (env.ACCESS_CLIENT_ID) {
      headers["CF-Access-Client-Id"] = env.ACCESS_CLIENT_ID;
      headers["CF-Access-Client-Secret"] = env.ACCESS_CLIENT_SECRET;
    }
    const response = await fetch(new URL("/api/v1/mail", env.COINROOST_URL), {
      method: "POST",
      headers,
      body: raw,
      redirect: "manual",
    });
    if (response.status === 200 || response.status === 201) return;
    if (response.status >= 400 && response.status < 500) {
      message.setReject(`Coinroost refused the message (${response.status})`);
      return;
    }
    throw new Error(`Coinroost answered ${response.status}`);
  },
};
