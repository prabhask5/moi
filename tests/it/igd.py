"""A small UPnP Internet Gateway Device for tests/upnp_it.rs (ARCHITECTURE.md § The house): it
answers the search for a gateway over UDP, describes itself over HTTP and keeps port mappings the
way routers do: a port another machine has is refused (718), one that is not there is 714. It runs in
a container of scripts/it-services.sh; nothing is forwarded anywhere."""

import http.server
import re
import socket
import struct
import threading

SERVICE = "urn:schemas-upnp-org:service:WANIPConnection:1"
GATEWAY = "urn:schemas-upnp-org:device:InternetGatewayDevice:1"
MAPPINGS = {}
LOCK = threading.Lock()


def own_address():
    return socket.gethostbyname(socket.gethostname())


def field(body, name):
    found = re.search(r"<%s>(.*?)</%s>" % (name, name), body, re.S)
    return found.group(1) if found else ""


def ssdp():
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM, socket.IPPROTO_UDP)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    sock.bind(("0.0.0.0", 1900))
    try:
        group = struct.pack("4s4s", socket.inet_aton("239.255.255.250"), socket.inet_aton("0.0.0.0"))
        sock.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, group)
    except OSError:
        pass
    while True:
        data, sender = sock.recvfrom(4096)
        text = data.decode("utf-8", "replace")
        if text.startswith("M-SEARCH") and (GATEWAY in text or "ssdp:all" in text):
            answer = (
                "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=120\r\nEXT:\r\nST: %s\r\n"
                "USN: uuid:moi-it-igd::%s\r\nLOCATION: http://%s:5000/rootDesc.xml\r\n\r\n"
            ) % (GATEWAY, GATEWAY, own_address())
            sock.sendto(answer.encode(), sender)


DESCRIPTION = (
    '<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device>'
    "<deviceType>%s</deviceType><deviceList><device><deviceList><device><serviceList><service>"
    "<serviceType>%s</serviceType><serviceId>urn:upnp-org:serviceId:WANIPConn1</serviceId>"
    "<SCPDURL>/WANIPCn.xml</SCPDURL><controlURL>/ctl/IPConn</controlURL><eventSubURL>/evt/IPConn</eventSubURL>"
    "</service></serviceList></device></deviceList></device></deviceList></device></root>"
) % (GATEWAY, SERVICE)


def envelope(inner):
    return (
        '<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" '
        's:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body>%s</s:Body></s:Envelope>'
    ) % inner


def fault(code, said):
    return 500, envelope(
        '<s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail>'
        '<UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>%d</errorCode>'
        "<errorDescription>%s</errorDescription></UPnPError></detail></s:Fault>" % (code, said)
    )


def done(action, inner=""):
    return 200, envelope('<u:%sResponse xmlns:u="%s">%s</u:%sResponse>' % (action, SERVICE, inner, action))


def act(action, body):
    port = field(body, "NewExternalPort")
    with LOCK:
        if action == "GetExternalIPAddress":
            return done(action, "<NewExternalIPAddress>203.0.113.7</NewExternalIPAddress>")
        if action == "GetSpecificPortMappingEntry":
            if port not in MAPPINGS:
                return fault(714, "NoSuchEntryInArray")
            client, inside, description, lease = MAPPINGS[port]
            return done(
                action,
                "<NewInternalPort>%s</NewInternalPort><NewInternalClient>%s</NewInternalClient>"
                "<NewEnabled>1</NewEnabled><NewPortMappingDescription>%s</NewPortMappingDescription>"
                "<NewLeaseDuration>%s</NewLeaseDuration>" % (inside, client, description, lease),
            )
        if action == "AddPortMapping":
            client = field(body, "NewInternalClient")
            if port in MAPPINGS and MAPPINGS[port][0] != client:
                return fault(718, "ConflictInMappingEntry")
            MAPPINGS[port] = (
                client,
                field(body, "NewInternalPort"),
                field(body, "NewPortMappingDescription"),
                field(body, "NewLeaseDuration"),
            )
            return done(action)
        if action == "DeletePortMapping":
            if MAPPINGS.pop(port, None) is None:
                return fault(714, "NoSuchEntryInArray")
            return done(action)
    return fault(401, "Invalid Action")


class Handler(http.server.BaseHTTPRequestHandler):
    def answer(self, status, body, kind="text/xml"):
        data = body.encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/rootDesc.xml":
            self.answer(200, DESCRIPTION)
        else:
            self.answer(404, "")

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", "0"))).decode("utf-8", "replace")
        action = self.headers.get("SOAPAction", "").strip('"').split("#")[-1]
        if self.path != "/ctl/IPConn":
            self.answer(404, "")
            return
        status, text = act(action, body)
        self.answer(status, text)

    def log_message(self, *args):
        pass


threading.Thread(target=ssdp, daemon=True).start()
http.server.ThreadingHTTPServer(("0.0.0.0", 5000), Handler).serve_forever()
