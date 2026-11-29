"""Authenticated loopback control transport for the isolated fixture."""

import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import threading

def serve(self):
    fixture=self
    class Handler(BaseHTTPRequestHandler):
        def setup(self):
            super().setup()
            self.connection.settimeout(5)
        def log_message(self,*_):pass
        def do_POST(self):
            try:
                if not hmac.compare_digest(self.headers.get('Authorization',''),'Bearer '+fixture.control_token):
                    raise ValueError('control_unauthorized')
                size=int(self.headers.get('Content-Length','0'))
                if not 0<=size<=8192:raise ValueError('control_body_bound')
                body=json.loads(self.rfile.read(size))
                name=self.path.strip('/')
                allowed=['topology','runtimeFor','ownerOf','killAm','restoreAm','prepareTurn',
                         'releaseTurn','oracle','captureFailure','titleEffects','titleIntent','skillEffects',
                         'drainOwner','restartDrained','peerWriteEvidence','preparedReady','preparedEvidence','preparedRuntimeEvidence',
                         'observeScale','observeNeverReady','liveOwnerLease','lifecycleSnapshot',
                         'organizationMembership','configurationLog','configurationDispatch','publicationEvidence',
                         'retirementPurge','retirementTitleDeferral','removeRuntimePod','artifactPublicationAbort','artifactPublicationRace','preparedSchemaBarrier',
                         'preparedSchemaRace','preparedSchemaRefusals','writerPublicationAbort','writerPublicationEvidence',
                         'runtimeLossPublicationAbort','runtimeLossEvidence','runtimeInventoryAuthority',
                         'shareRedemptionPublicationAbort','accessProposalAbort','provenanceBackfill','seedOversizeFile',
                         'attachmentIdentity','repairPreparedForward']
                if name not in allowed:raise ValueError('control_route')
                value=getattr(fixture,name)(**body); status=200
            except Exception as exc:
                value={'error':type(exc).__name__+':'+str(exc)};status=500
                fixture.record('adapter_error',route=self.path,error=value['error'])
            raw=json.dumps(value).encode()
            self.send_response(status);self.send_header('Content-Type','application/json')
            self.send_header('Content-Length',str(len(raw)));self.end_headers();self.wfile.write(raw)
    self.server=ThreadingHTTPServer(('127.0.0.1',0),Handler)
    self.server.daemon_threads=False
    self.thread=threading.Thread(target=self.server.serve_forever,daemon=True);self.thread.start()
    return 'http://127.0.0.1:'+str(self.server.server_port)
