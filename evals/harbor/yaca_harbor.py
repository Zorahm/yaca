import hashlib
import json
import os
import shlex
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import Literal

from harbor.agents.base import BaseAgent
from harbor.agents.options import AgentOptions
from harbor.environments.base import BaseEnvironment
from harbor.models.agent.context import AgentContext


@dataclass(frozen=True)
class InferenceRoute:
    provider_id: str
    protocol: Literal["openai", "anthropic"]
    base_url: str
    token_env: str
    model_id: str
    display_name: str
    input_price: float = 0.0
    output_price: float = 0.0
    cache_read: float | None = None
    context_max: int = 262_144
    max_output: int = 65_536
    supports_effort: bool = True
    supports_thinking: bool = True
    supported_efforts: tuple[str, ...] = ("low", "medium", "high", "extra", "max")


ROUTES: dict[str, InferenceRoute] = {
    "huggingface/deepseek-ai/DeepSeek-V4.1-Flash:deepinfra": InferenceRoute(
        provider_id="hf-harbor",
        protocol="openai",
        base_url="https://router.huggingface.co/v1",
        token_env="HF_TOKEN",
        model_id="deepseek-ai/DeepSeek-V4.1-Flash:deepinfra",
        display_name="DeepSeek V4.1 Flash via HF and DeepInfra",
        input_price=0.2,
        output_price=0.6,
        cache_read=0.006,
        context_max=1_048_576,
        max_output=393_216,
        supported_efforts=("low", "high"),
    ),
    "deepseek/deepseek-flash": InferenceRoute(
        provider_id="deepseek",
        protocol="openai",
        base_url="https://api.deepseek.com",
        token_env="DEEPSEEK_API_KEY",
        model_id="deepseek-flash",
        display_name="DeepSeek V4.1 Flash 1017 via DeepSeek",
        # Use peak rates for the estimate. Actual DeepSeek billing varies by time.
        input_price=0.3,
        output_price=1.2,
        cache_read=0.006,
        context_max=1_048_576,
        max_output=393_216,
        supported_efforts=("low", "high"),
    ),
}

PROVIDER_DEFAULTS: dict[str, tuple[Literal["openai", "anthropic"], str, str]] = {
    "huggingface": ("openai", "https://router.huggingface.co/v1", "HF_TOKEN"),
    "hf": ("openai", "https://router.huggingface.co/v1", "HF_TOKEN"),
    "deepseek": ("openai", "https://api.deepseek.com", "DEEPSEEK_API_KEY"),
    "openai": ("openai", "https://api.openai.com/v1", "OPENAI_API_KEY"),
    "openrouter": ("openai", "https://openrouter.ai/api/v1", "OPENROUTER_API_KEY"),
    "deepinfra": ("openai", "https://api.deepinfra.com/v1/openai", "DEEPINFRA_API_KEY"),
    "anthropic": ("anthropic", "https://api.anthropic.com", "ANTHROPIC_API_KEY"),
}


def resolve_route(model_name: str | None) -> InferenceRoute:
    if not model_name:
        raise ValueError("Harbor model_name must be set.")
    if model_name in ROUTES:
        return ROUTES[model_name]

    if "/" in model_name:
        prefix, rest = model_name.split("/", 1)
    else:
        prefix, rest = "openai", model_name

    prefix_lower = prefix.lower()
    if prefix_lower in PROVIDER_DEFAULTS:
        protocol, default_base_url, default_token_env = PROVIDER_DEFAULTS[prefix_lower]
        provider_id = "hf-harbor" if prefix_lower in ("huggingface", "hf") else prefix_lower
        model_id = rest
    else:
        protocol = "anthropic" if os.environ.get("YACA_HARBOR_PROTOCOL") == "anthropic" else "openai"
        default_base_url = (
            os.environ.get("YACA_HARBOR_BASE_URL")
            or os.environ.get("OPENAI_BASE_URL")
            or "https://router.huggingface.co/v1"
        )
        default_token_env = os.environ.get("YACA_HARBOR_TOKEN_ENV") or (
            "ANTHROPIC_API_KEY" if protocol == "anthropic" else "HF_TOKEN"
        )
        provider_id = "harbor-custom"
        model_id = model_name

    base_url = os.environ.get("YACA_HARBOR_BASE_URL") or (
        os.environ.get("ANTHROPIC_BASE_URL")
        if protocol == "anthropic" and os.environ.get("ANTHROPIC_BASE_URL")
        else os.environ.get("OPENAI_BASE_URL")
        if protocol == "openai" and prefix_lower == "openai" and os.environ.get("OPENAI_BASE_URL")
        else default_base_url
    )
    token_env = os.environ.get("YACA_HARBOR_TOKEN_ENV") or default_token_env

    return InferenceRoute(
        provider_id=provider_id,
        protocol=protocol,
        base_url=base_url,
        token_env=token_env,
        model_id=model_id,
        display_name=model_name,
    )


def linux_binary() -> Path:
    value = os.environ.get("YACA_HARBOR_BINARY")
    if not value:
        raise ValueError("Set YACA_HARBOR_BINARY to the Linux yaca executable.")
    path = Path(value).expanduser().resolve()
    with path.open("rb") as executable:
        if executable.read(4) != b"\x7fELF":
            raise ValueError(f"Expected a Linux ELF executable: {path}")
    return path


def linux_runtime() -> Path | None:
    value = os.environ.get("YACA_HARBOR_RUNTIME")
    if not value:
        return None
    path = Path(value).expanduser().resolve()
    if not (path / "ld-linux").is_file():
        raise ValueError(f"Expected the Linux dynamic loader at {path / 'ld-linux'}")
    return path


class YacaOptions(AgentOptions):
    effort: Literal["low", "medium", "high", "extra", "max"] = "low"


class YacaAgent(BaseAgent):
    options_model = YacaOptions
    _version: str | None = None

    @classmethod
    def preflight(cls, kwargs=None, env=None):
        super().preflight(kwargs, env)
        linux_binary()
        linux_runtime()

    @staticmethod
    def name() -> str:
        return "yaca"

    def version(self) -> str | None:
        return self._version

    async def setup(self, environment: BaseEnvironment) -> None:
        route = resolve_route(self.model_name)
        self._route = route

        binary = linux_binary()
        with binary.open("rb") as executable:
            self._version = hashlib.file_digest(executable, "sha256").hexdigest()[:12]

        result = await environment.exec("mktemp -d /tmp/yaca-harbor.XXXXXXXX")
        if result.return_code:
            raise RuntimeError(f"Could not create the Yaca setup directory: {result.stderr}")
        run_dir = PurePosixPath(result.stdout.strip())
        container_binary = str(run_dir / "yaca")
        self._config = str(run_dir / "config")
        self._command = [container_binary]

        runtime = linux_runtime()
        if runtime is not None:
            container_runtime = str(run_dir / "runtime")
            loader = str(run_dir / "runtime" / "ld-linux")
            result = await environment.exec(shlex.join(["mkdir", container_runtime]))
            if result.return_code:
                raise RuntimeError(f"Could not create the Yaca runtime directory: {result.stderr}")
            await environment.upload_dir(runtime, container_runtime)
            self._command = [loader, "--library-path", container_runtime, container_binary]

        model_entry: dict[str, object] = {
            "id": route.model_id,
            "displayName": route.display_name,
            "contextMax": route.context_max,
            "maxOutput": route.max_output,
            "pricing": {"input": route.input_price, "output": route.output_price},
            "supportsEffort": route.supports_effort,
            "supportsThinking": route.supports_thinking,
            "reasoning": {"supportedEfforts": list(route.supported_efforts)},
        }
        if route.cache_read is not None:
            model_entry["cacheRead"] = route.cache_read

        providers = {"list": [{
            "id": route.provider_id,
            "displayName": route.display_name,
            "protocol": route.protocol,
            "baseUrl": route.base_url,
            "models": [model_entry],
        }]}
        await environment.upload_file(binary, container_binary)
        executables = [container_binary] if runtime is None else [container_binary, loader]
        result = await environment.exec(shlex.join(["chmod", "755", *executables]), user="root")
        if result.return_code:
            raise RuntimeError(f"Could not make the Yaca binary executable: {result.stderr}")

        config_dir = shlex.quote(self._config + "/Yaca")
        config_file = shlex.quote(self._config + "/Yaca/providers.json")
        config_json = shlex.quote(json.dumps(providers))
        result = await environment.exec(
            f"mkdir -p {config_dir} && printf '%s' {config_json} >{config_file}"
        )
        if result.return_code:
            raise RuntimeError(f"Could not write providers.json: {result.stderr}")

        result = await environment.exec(shlex.join([*self._command, "--help"]))
        if result.return_code:
            details = result.stderr or result.stdout or f"exit status {result.return_code}"
            raise RuntimeError(f"Linux Yaca executable failed its startup check: {details}")

    async def _detect_workdir(self, environment: BaseEnvironment) -> str:
        result = await environment.exec("pwd")
        workdir = (result.stdout or "").strip() if result.return_code == 0 else ""
        if workdir and workdir.startswith("/"):
            return workdir
        return "/app"

    async def run(self, instruction: str, environment: BaseEnvironment, context: AgentContext) -> None:
        route = self._route
        token = os.environ.get(route.token_env, "").strip()
        if not token:
            raise ValueError(f"Set {route.token_env} for the selected inference route.")

        workdir = await self._detect_workdir(environment)
        stdout = shlex.quote(str(self.environment_logs_dir / "yaca.jsonl"))
        stderr = shlex.quote(str(self.environment_logs_dir / "yaca.stderr"))
        argv = [
            *self._command,
            "--project", workdir,
            "--provider", route.provider_id,
            "--model", route.model_id,
            "--mode", "auto",
            "--permissions", "allow",
            "--effort", self.options.effort,
            "--no-checkpoints",
            "--no-lsp",
            "--no-bundled-skills",
            "--keep-background",
            "--jsonl",
            "--",
            instruction,
        ]
        key_env = route.provider_id.upper().replace("-", "_") + "_API_KEY"
        result = await environment.exec(
            f"exec {shlex.join(argv)} >{stdout} 2>{stderr}",
            cwd=workdir,
            env={
                "XDG_CONFIG_HOME": self._config,
                key_env: token,
            },
        )
        if result.return_code:
            # Let Harbor's verifier still grade the workspace when Yaca ran and
            # hit a soft turn failure (e.g. step_limit or provider error mid-run);
            # only abort the trial when the binary never started a turn at all.
            started = await environment.exec(
                f"grep -q '\"turnStarted\"' {stdout} 2>/dev/null"
            )
            if started.return_code != 0:
                raise RuntimeError(
                    f"Yaca exited with status {result.return_code} before starting a turn. "
                    "See yaca.jsonl and yaca.stderr."
                )
            context.metadata = {
                **(context.metadata or {}),
                "yaca_exit_code": result.return_code,
            }

    def populate_context_post_run(self, context: AgentContext) -> None:
        log = self.logs_dir / "yaca.jsonl"
        if not log.is_file():
            return
        usage = None
        last_error = None
        with log.open(encoding="utf-8") as events:
            for line in events:
                try:
                    event = json.loads(line)
                except json.JSONDecodeError:
                    # A timeout can leave a partial event on the last line.
                    continue
                if event.get("type") == "usageUpdated":
                    usage = event.get("usage")
                elif event.get("type") == "error":
                    last_error = event.get("code")
        if usage is None:
            return

        counts = usage["total"]
        context.n_input_tokens = counts["input"] + counts["cacheRead"] + counts["cacheWrite"]
        context.n_cache_tokens = counts["cacheRead"]
        context.n_output_tokens = counts["output"]
        metadata = {**(context.metadata or {}), "yaca_cost_estimate_usd": usage["costUsd"]}
        if last_error:
            metadata["yaca_last_error"] = last_error
        context.metadata = metadata
