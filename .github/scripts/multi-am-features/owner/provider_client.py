"""Bounded TLS requests to the synthetic provider through its owned socket."""

import http.client
import json
import socket
import urllib.parse


def provider(self, method, path, body=None):
    raw=json.dumps(body).encode() if body is not None else None
    port=urllib.parse.urlsplit(self.provider_origin).port
    connection=http.client.HTTPSConnection('provider.localhost.direct',port,context=self.tls,timeout=10)
    # Pin the owned loopback forwarding socket while preserving real SNI,
    # hostname verification and the default public CA root set.
    connection.sock=self.tls.wrap_socket(socket.create_connection(('127.0.0.1',port),timeout=10),
        server_hostname='provider.localhost.direct')
    try:
        connection.request(method,path,body=raw,headers={'Content-Type':'application/json',
            'Authorization':'Bearer '+self.secret['provider_control']})
        response=connection.getresponse();data=response.read(1024*1024+1)
        if len(data)>1024*1024:raise RuntimeError('provider_output_bound')
        if response.status!=200:raise RuntimeError('provider_http_'+str(response.status))
        return json.loads(data)
    finally:connection.close()
