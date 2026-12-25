"""Offline, fail-closed validator for the bundled OpenAI catalog and its evidence."""
import copy
import hashlib
import json
from pathlib import Path
import re
import sys
from jsonschema import Draft202012Validator, FormatChecker

ROOT = Path(__file__).resolve().parents[1]
EXPECTED = {
    'gpt-5.6-sol', 'gpt-5.6-terra', 'gpt-5.6-luna', 'gpt-6-sol',
    'gpt-6-astra', 'gpt-6.1-sol', 'gpt-6.2-sol', 'gpt-6.3-astra', 'gpt-6-luna',
    'gpt-5.5', 'gpt-5.5-pro',
}
# Model pages that do not carry the "reasoning.effort supports ..." sentence.
# Their effort options cannot be read off that sentence, so the validator uses
# the strongest evidence that exists for the model:
#   EFFORT_FROM_PAGE  - the page names the accepted fixed-effort values;
#   GUIDE_ONLY_EFFORT - the page only states that `none` is rejected, and the
#                       archived official reasoning guide (guide_source) only
#                       confirms the field is honoured on both protocols.
# For GUIDE_ONLY_EFFORT no official source lists the accepted values. The
# option list below is an explicit product decision, not a documented fact:
# the catalog ships it so the model is usable, the validator pins it to exactly
# the declared list, and such a model may never be marked reference-reviewed.
REASONING_GUIDE_URL = 'https://developers.openai.com/api/docs/guides/reasoning'
EFFORT_FROM_PAGE = {'gpt-6.3-astra': 'choose `low`, `medium`, `high`, `xhigh`, or `max`'}
# model_id -> the inferred option list. Nothing downstream may widen it without
# official evidence; replace the entry (and move the model out of this map) as
# soon as OpenAI documents the accepted values.
INFERRED_EFFORT_OPTIONS = {'gpt-6.2-sol': ['low', 'medium', 'high', 'xhigh', 'max']}
GUIDE_ONLY_EFFORT = set(INFERRED_EFFORT_OPTIONS)
EFFORT_VALUES = r'\b(none|low|medium|high|xhigh|max|minimal)\b'
# Input modalities the runtime enum (schema + model_catalog.rs) can express.
MODALITY_ENUM = {'text', 'image', 'video', 'file'}


def keys(obj, expected):
    if not isinstance(obj, dict) or set(obj) != set(expected.split()):
        raise ValueError(f'Unknown or missing fields: expected {expected}, got {obj}')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def effort_options_from_source(mid, source):
    """Effort options the archived evidence attests, in documented order.

    Shape 1: the page carries "reasoning.effort supports ..." and names the
             values and the official default.
    Shape 2: the page names the accepted fixed-effort values without a default.
    Shape 3: the page only states that `none` is rejected and the archived
             reasoning guide confirms the field is honoured on both protocols.
             No source lists the accepted values, so the list is the declared
             inference in INFERRED_EFFORT_OPTIONS and must be labelled as such.
    """
    text = source['markdown']
    match = re.search(r'[Rr]easoning\.effort supports:?\s*(.*?)\.', text.replace('`', ''), re.S)
    if match:
        return re.findall(EFFORT_VALUES, match.group(1))
    statement = EFFORT_FROM_PAGE.get(mid)
    if statement and statement in text:
        return re.findall(EFFORT_VALUES, statement)
    if mid in GUIDE_ONLY_EFFORT:
        require('The API rejects requests that set reasoning effort to `none`.' in text,
                'page must state the rejected effort: ' + mid)
        guide = source['guide_source']['markdown']
        link = f'](https://developers.openai.com/api/docs/models/{mid})'
        require(link + ' reject requests that set `reasoning.effort` (Responses) or '
                '`reasoning_effort` (Chat Completions) to `none`.' in guide,
                'guide must attest the rejection on both protocols: ' + mid)
        return list(INFERRED_EFFORT_OPTIONS[mid])
    raise ValueError('effort options have no evidence: ' + mid)


def validate_legacy(catalog, sources):
    keys(catalog, 'schema_version kind revision activation coverage models')
    require(catalog['schema_version'] == 1 and catalog['revision'] == 1, 'version')
    require(catalog['kind'] == 'timem.provider_model_catalog', 'kind')
    require(catalog['activation'] == 'pending_runtime_integration', 'not runtime-ready')
    require(catalog['coverage'] == 'specified_model_pages_only', 'coverage')
    keys(sources, 'schema_version sources')
    require(sources['schema_version'] == 1, 'sources version')
    require(set(sources['sources']) == EXPECTED, 'source coverage')
    require(len(catalog['models']) == len(EXPECTED), 'model count')
    require({m['model_id'] for m in catalog['models']} == EXPECTED, 'model identities')
    for model in catalog['models']:
        keys(model, 'id revision provider_id model_id label connection dimensions profiles documented_facts')
        mid = model['model_id']
        source = sources['sources'][mid]
        # guide_source is optional: only a model whose page does not list its
        # effort options carries the archived reasoning-guide snapshot.
        keys(source, 'url retrieved_url retrieved_at sha256 markdown guide_source'
             if 'guide_source' in source else 'url retrieved_url retrieved_at sha256 markdown')
        text = source['markdown']
        require(source['url'] == f'https://developers.openai.com/api/docs/models/{mid}', 'source URL')
        require(source['retrieved_url'] == source['url'] + '.md', 'retrieval URL')
        require(hashlib.sha256(text.encode()).hexdigest() == source['sha256'], 'snapshot hash')
        if 'guide_source' in source:
            require(mid in GUIDE_ONLY_EFFORT, 'guide evidence for a page-attested model: ' + mid)
            guide = source['guide_source']
            keys(guide, 'url retrieved_url retrieved_at sha256 markdown')
            require(guide['url'] == REASONING_GUIDE_URL
                    and guide['retrieved_url'] == REASONING_GUIDE_URL + '.md', 'guide URL')
            require(hashlib.sha256(guide['markdown'].encode()).hexdigest() == guide['sha256'],
                    'guide snapshot hash')
        else:
            require(mid not in GUIDE_ONLY_EFFORT, 'missing guide evidence: ' + mid)
        require(f'Model ID: `{mid}`' in text, 'source model mismatch')
        require(model['id'] == 'openai/' + mid and model['provider_id'] == 'openai', 'pair identity')
        require(model['revision'] == 1 and model['label'] == text.splitlines()[0][2:], 'identity metadata')
        require(model['connection'] == {
            'default_base_url': 'https://api.openai.com/v1',
            'allow_base_url_override': True, 'auth_handler': 'bearer_api_key',
        }, 'connection contract')
        require(len(model['dimensions']) == 1, 'unverified dimension added')
        dim = model['dimensions'][0]
        keys(dim, 'id label type allow_unset initial_selection service_default options source_refs')
        require(dim['id'] == 'reasoning.effort' and dim['type'] == 'enum', 'dimension handler')
        require(dim['allow_unset'] is True and dim['initial_selection'] == {'state': 'unset'}, 'unset semantics')
        options = effort_options_from_source(mid, source)
        for option in dim['options']:
            keys(option, 'id label')
            require(isinstance(option['label'], str) and option['label'], 'option label')
        require([o['id'] for o in dim['options']] == options, 'options differ from source')
        default = re.search(r'(\w+) \(default\)', match.group(0).replace('`', '')) if (match := re.search(
            r'[Rr]easoning\.effort supports:?\s*(.*?)\.', text.replace('`', ''), re.S)) else None
        require(dim['service_default'] == (default.group(1) if default else None), 'invented default')
        require(dim['source_refs'] == [mid], 'dimension evidence')
        protocols = []
        for label, protocol, route in [
            ('Responses', 'openai-responses', '/responses'),
            ('Chat Completions', 'openai-compatible', '/chat/completions'),
        ]:
            if not re.search(r'\| ' + re.escape(label) + r' \| [^\n]+ \| Supported \|', text):
                continue
            protocols.append(protocol)
            profile = next(p for p in model['profiles'] if p['protocol'] == protocol)
            keys(profile, 'protocol route dimension_ids function_calling source_refs')
            require(profile['route'] == route and profile['source_refs'] == [mid], 'protocol route/evidence')
            require(profile['dimension_ids'] == ['reasoning.effort'], 'unresolved dimension')
            expected = {'support': 'supported', 'require_selection': None}
            if protocol == 'openai-compatible' and mid in {'gpt-6-sol', 'gpt-6-luna'}:
                require('only with `reasoning_effort` set to `none`' in text, 'conditional tool evidence')
                expected = {'support': 'conditional', 'require_selection': {'dimension': 'reasoning.effort', 'equals': 'none'}}
            if protocol == 'openai-compatible' and mid == 'gpt-6.1-sol':
                require('Chat Completions is supported without\ntool calling' in text, 'no tools evidence')
                expected = {'support': 'unsupported', 'require_selection': None}
            if protocol == 'openai-compatible' and (mid in EFFORT_FROM_PAGE or mid in GUIDE_ONLY_EFFORT):
                require('Use the Responses API for function calling' not in text
                        and 'supported without\ntool calling' not in text, 'unexpected tool restriction')
                expected = {'support': 'supported', 'require_selection': None}
            require(profile['function_calling'] == expected, 'tool capability restriction')
        require([p['protocol'] for p in model['profiles']] == protocols, 'protocol whitelist')
        facts = model['documented_facts']
        keys(facts, 'source_refs input_modalities output_modalities context_window_tokens max_input_tokens max_output_tokens streaming default_snapshot')
        require(facts['source_refs'] == [mid], 'facts evidence')
        for field, pattern in [('context_window_tokens', r'- ([\d,]+) context window'),
                               ('max_input_tokens', r'- Maximum input tokens: ([\d,]+)'),
                               ('max_output_tokens', r'- ([\d,]+) max output tokens')]:
            match = re.search(pattern, text)
            require(facts[field] == (int(match.group(1).replace(',', '')) if match else None), 'invented limit: ' + field)
        for direction in ['input', 'output']:
            value = re.search(r'- ' + direction.capitalize() + r' modalities: (.+)', text).group(1).split(', ')
            documented = [v for v in value if v in MODALITY_ENUM]
            require(facts[direction + '_modalities'] == documented, 'modality evidence')
            # A modality the runtime enum cannot express must be left undeclared,
            # never dropped silently and never replaced by something else.
            require(set(facts[direction + '_modalities']) <= set(value), 'invented modality')
        features = text.split('## Supported features\n', 1)[1].split('\n## ', 1)[0]
        require(facts['streaming'] == ('supported' if '- streaming\n' in features else 'unknown'), 'stream evidence')
        # Current model pages no longer carry a "Default snapshot" line. When the
        # page states one the catalog must repeat it; when it does not, the only
        # truthful snapshot identity is the page's own model id.
        snapshot = re.search(r'- Default snapshot: `([^`]+)`', text)
        require(facts['default_snapshot'] == (snapshot.group(1) if snapshot else mid), 'snapshot evidence')


def validate(catalog, sources):
    schema = json.loads((ROOT / 'resources/provider_model_catalog.schema.json').read_text())
    Draft202012Validator.check_schema(schema)
    errors = list(Draft202012Validator(schema, format_checker=FormatChecker()).iter_errors(catalog))
    require(not errors, str(errors[0]) if errors else '')
    legacy = copy.deepcopy(catalog)
    legacy.pop('$schema')
    legacy['schema_version'] = legacy['revision'] = 1
    legacy['activation'] = 'pending_runtime_integration' # v1 evidence projection only
    for model in legacy['models']:
        mid = model['model_id']
        if mid in GUIDE_ONLY_EFFORT:
            # The effort options are not officially attested, so the profiles
            # must keep advertising that the API reference was not reviewed.
            # This is the only machine-visible trace of the inference: the
            # runtime does not consume binding_status.
            for profile in model['profiles']:
                require(profile['binding_status'] == 'pending_api_reference_review',
                        'inferred effort options cannot be reference-reviewed: ' + mid)
        model['revision'] = 1
        dims = model['dimensions']
        require(len(dims) == 2 and [d['id'] for d in dims] == ['api.protocol', 'reasoning.effort'], 'dimension identities')
        protocol, effort = dims
        values = [o['id'] for o in effort['options']]
        require(len(set(values)) == len(values), 'duplicate option')
        require(protocol['handler'] == 'api_protocol' and effort['handler'] == 'reasoning_effort', 'handler mismatch')
        require(protocol['ordered'] is False and protocol['allow_unset'] is False, 'protocol semantics')
        require(effort['ordered'] is True and effort['allow_unset'] is True, 'effort semantics')
        require(protocol['source_refs'] == [model['model_id']], 'protocol source')
        require([o['id'] for o in protocol['options']] == [p['protocol'] for p in model['profiles']], 'protocol options')
        require(protocol['default_policy'] == {'type':'explicit','value':'openai-responses','source':'product'}, 'protocol default')
        policy = effort['default_policy']
        require('official_value' in policy, 'effort default type')
        candidates = policy['fallback']['candidates']
        require(candidates == [v for v in values if v != 'none'], 'middle candidates')
        require(policy['official_value'] is None or policy['official_value'] in values, 'default outside options')
        default = policy['official_value'] or candidates[(len(candidates)-1)//2]
        if model['model_id'] in {'gpt-6-astra', 'gpt-6.3-astra'}:
            require(default == 'high', 'Astra middle default')
        expected_rules = []
        for profile in model['profiles']:
            # Every bundled profile must state required_tool_choice explicitly:
            # the runtime reads an absent value as "unsupported", so silence here
            # would quietly downgrade a model instead of failing the review.
            require(isinstance(profile.get('required_tool_choice'), bool),
                    'required_tool_choice must be declared: ' + model['model_id'] + '/' + profile['protocol'])
            profile.pop('required_tool_choice')
            is_chat = profile['protocol'] == 'openai-compatible'
            require(profile['bindings'] == [{'dimension':'reasoning.effort','handler':'enum_body_field','path':'/reasoning_effort' if is_chat else '/reasoning/effort'}], 'binding mismatch')
            support = profile['function_calling']
            if support == 'conditional':
                expected_rules.append({'id':'chat-native-tools-require-none','when':{'all':[{'dimension':'api.protocol','equals':'openai-compatible'},{'context':'tool_mode','equals':'native_function_calling'}]},'effects':[{'type':'fixed_selection','dimension':'reasoning.effort','value':'none','send_policy':'explicit'}],'reason':'此模型通过 Chat Completions 使用原生函数调用时必须关闭推理。若要开启推理，请切换到 Responses。','source_refs':[model['model_id']]})
                require('none' in values, 'fixed value outside options')
            if support == 'unsupported':
                expected_rules.append({'id':'native-tools-disable-chat','when':{'all':[{'context':'tool_mode','equals':'native_function_calling'}]},'effects':[{'type':'disable_option','dimension':'api.protocol','value':'openai-compatible'}],'reason':'此模型的 Chat Completions 不支持原生函数调用，请使用 Responses。','source_refs':[model['model_id']]})
            profile['function_calling'] = {'support': support, 'require_selection': {'dimension':'reasoning.effort','equals':'none'} if support == 'conditional' else None}
            profile.pop('bindings')
            profile.pop('binding_status')
        require(model.pop('constraints') == expected_rules, 'missing or conflicting constraints')
        limits = model.pop('limits')
        require(limits.pop('source_refs') == [model['model_id']], 'limits evidence')
        model['documented_facts'].update(limits)
        effort['service_default'] = policy['official_value']
        effort['initial_selection'] = {'state':'unset'}
        for key in ['default_policy','ordered','handler','ui']:
            effort.pop(key)
        model['dimensions'] = [effort]
    # Reuse independent source-evidence checks from v1; this projection is validation-only,
    # never a loader or migration path for the application.
    validate_legacy(legacy, sources)


def main():
    catalog = json.loads((ROOT / 'resources/openai_model_catalog.json').read_text())
    sources = json.loads((ROOT / 'resources/openai_model_catalog.sources.json').read_text())
    validate(catalog, sources)
    print(f"PASS: Draft 2020-12 schema + {len(EXPECTED)} model evidence/default/constraint/binding checks")
    if '--self-test' in sys.argv:
        def unknown(c): c['models'][0]['dimensions'][1]['magic'] = True
        def option(c): c['models'][0]['dimensions'][1]['options'].append({'id':'minimal','label':'Minimal'})
        def by_id(c, mid): return next(m for m in c['models'] if m['model_id'] == mid)
        def default(c): by_id(c, 'gpt-6-astra')['dimensions'][1]['default_policy']['official_value'] = 'medium'
        def invented_default(c): by_id(c, 'gpt-6.3-astra')['dimensions'][1]['default_policy']['official_value'] = 'medium'
        def restriction(c): by_id(c, 'gpt-6-sol')['constraints'] = []
        def limit(c): by_id(c, 'gpt-5.5')['limits']['max_input_tokens'] = 922000
        def activation(c): c['activation'] = 'active'
        def binding(c): c['models'][0]['profiles'][0]['bindings'][0]['path'] = '/reasoning_effort'
        def handler(c): c['models'][0]['dimensions'][1]['handler'] = 'magic'
        def middle(c): by_id(c, 'gpt-6-astra')['dimensions'][1]['default_policy']['fallback']['candidates'] = ['low']
        def fixed(c): by_id(c, 'gpt-6-sol')['constraints'][0]['effects'][0]['value'] = 'high'
        def duplicate(c): by_id(c, 'gpt-6-sol')['constraints'] *= 2
        def unattested_none(c): by_id(c, 'gpt-6.3-astra')['dimensions'][1]['options'].insert(0, {'id': 'none', 'label': 'none'})
        def unattested_none_62(c): by_id(c, 'gpt-6.2-sol')['dimensions'][1]['options'].insert(0, {'id': 'none', 'label': 'none'})
        def invented_chat_ban(c): by_id(c, 'gpt-6.3-astra')['constraints'] = copy.deepcopy(by_id(c, 'gpt-6.1-sol')['constraints'])
        def reviewed_inference(c):
            for p in by_id(c, 'gpt-6.2-sol')['profiles']: p['binding_status'] = 'api_reference_reviewed'
        def widened_inference(c): by_id(c, 'gpt-6.2-sol')['dimensions'][1]['options'].insert(1, {'id': 'minimal', 'label': 'minimal'})
        for mutate in [unknown,option,default,invented_default,restriction,limit,activation,binding,handler,middle,fixed,duplicate,unattested_none,unattested_none_62,invented_chat_ban,reviewed_inference,widened_inference]:
            invalid = copy.deepcopy(catalog)
            mutate(invalid)
            try:
                validate(invalid, sources)
            except ValueError:
                print('PASS: rejects', mutate.__name__)
            else:
                raise AssertionError('Accepted invalid catalog: ' + mutate.__name__)


if __name__ == '__main__':
    main()
