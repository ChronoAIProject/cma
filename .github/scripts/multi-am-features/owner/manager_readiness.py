"""Bounded Manager process and serving checks for the isolated fixture."""

import json
import urllib.error

from common import require_feature_fixture

def wait_http_ready(fixture, am, origin):
    def ready():
        try:
            if fixture.client.http(origin, 'GET', '/ready')[0] == 200:
                return True
        except (OSError, urllib.error.URLError):
            pass
        pod = fixture.client.kjson(['get', 'pod', 'am-' + am + '-0', '-o', 'json'])
        if pod.get('status', {}).get('phase') == 'Failed':
            raise RuntimeError('am_exited_before_ready_' + am)
        return False
    fixture.client.wait(ready, 150, 'am_not_ready_' + am)


def wait_am(self, am, renew=False):
    name='am-'+am+'-0'
    def pod_ready():
        raw=self.client.k(['get','pod',name,'-o','json','--ignore-not-found'])
        if not raw.strip():return None
        p=json.loads(raw)
        if p.get('status',{}).get('phase')=='Failed':raise RuntimeError('am_failed_'+am)
        return p if any(c.get('type')=='Ready' and c.get('status')=='True' for c in p.get('status',{}).get('conditions',[])) else None
    self.client.wait(pod_ready,150,'am_pod_not_ready_'+am)
    self.origins[am]=self.client.forward(name,8080,renew=renew)
    wait_http_ready(self, am, self.origins[am])


def repairPreparedForward(self, am):
    require_feature_fixture(self, kind='prepared')
    if am not in ('a', 'b'):
        raise ValueError('prepared_forward_manager_required')
    name = 'am-' + am + '-0'
    child, origin = self.client.forwards[(name, 8080)]
    was_running = child.poll() is None
    if self.client.forward(name, 8080, renew=True) != origin:
        raise RuntimeError('prepared_forward_origin_changed')
    # The forward can listen while the replacement process still cannot serve.
    wait_http_ready(self, am, origin)
    return {'outcome': 'renewed_running' if was_running else 'reopened'}
