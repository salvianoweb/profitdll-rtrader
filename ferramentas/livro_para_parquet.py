# -*- coding: utf-8 -*-
"""Os livros gravados pelo RTrader (dados/livros/*.livro) -> C:\\rtrader\\mercado\\<dia>\\, em tabelas parquet: o
livro por preco vira bookdepth_HHMMSS_uuuuuu.parquet; o livro ordem a ordem, offerbook_* e precoteorico_*. So' apaga o .livro depois
de conferir o parquet.

    python livro_para_parquet.py [--destino C:\\rtrader\\mercado] [--guardar] [arquivos...]
    python livro_para_parquet.py --teste
"""
import argparse
import struct
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq

AQUI = Path(__file__).resolve().parent.parent
BRASILIA = timezone(timedelta(hours=-3))
CABECALHO = b"RTLIVRO1"
NIVEIS = 50
# o passo em que o preco se gravou, pelo comeco do nome (o mesmo de `passo` em src/livros.rs)
PASSO = {"WIN": 5.0, "IND": 5.0, "WDO": 0.5, "DOL": 0.5, "BIT": 20.0}
OUTRO = 0.001
CAB = struct.Struct("<BBqQQ")
NIVEL = struct.Struct("<iIH")
ESQUEMA = pa.schema([("ticker", pa.string()), ("ts_local_ns", pa.int64())]
                    + [(f"{lado}_{c}", pa.list_(t)) for lado in ("bid", "ask")
                       for c, t in (("price", pa.float64()), ("qtd", pa.int64()), ("count", pa.int32()))])
LINHAS = 20_000          # por arquivo

# o livro ordem a ordem: o registro, as acoes e as marcas de src/ofertas.rs
OFERTAS = b"RTOFERT1"
OFERTA = np.dtype([("chegou", "<i8"), ("hora", "<i8"), ("numero", "<i8"), ("preco", "<f8"), ("qtd", "<i4"), ("corretora", "<i4"), ("posicao", "<i4"),
                   ("acao", "u1"), ("lado", "u1"), ("marcas", "u1"), ("casa", "u1")])
INTEIRO, TEORICO, PERDIDAS = 4, 100, 101
VEIO = {"has_price": 1, "has_qtd": 2, "has_date": 4, "has_offer_id": 8, "has_agent": 16}
ULTIMA, PRIMEIRA = 32, 64
SEM_HORA = -2 ** 63
ESQUEMA_OFERTAS = pa.schema([("ticker", pa.string()), ("action", pa.int8()), ("position", pa.int32()), ("side", pa.int8()), ("qtd", pa.int64()),
                             ("agent", pa.int32()), ("offer_id", pa.int64()), ("price", pa.float64())] + [(c, pa.bool_()) for c in VEIO]
                            + [("data_oferta", pa.string()), ("ts_local_ns", pa.int64()), ("last_packet", pa.bool_()), ("first_packet", pa.bool_())])
ESQUEMA_TEORICO = pa.schema([("ticker", pa.string()), ("preco", pa.float64()), ("qtd", pa.int64()), ("ts_local_ns", pa.int64())])
LINHAS_OFERTAS = 500_000


def ler(dados: bytes, tickers: list[str]):
    """(casa, ns, [compra, venda]) de cada retrato; cada lado = [(preco, qtd, ofertas), ...]. O ultimo registro cortado para."""
    if dados[:8] != CABECALHO:
        raise ValueError("nao e' um arquivo de livro do RTrader")
    passo = [PASSO.get(t[:3], OUTRO) for t in tickers]
    antes = [[[(0, 0, 0)] * NIVEIS for _ in range(2)] for _ in tickers]
    p, fim = 8, len(dados)
    while p + CAB.size <= fim:
        a, _teorico, ns, compra, venda = CAB.unpack_from(dados, p)
        n = compra.bit_count() + venda.bit_count()
        if p + CAB.size + n * NIVEL.size > fim:
            return
        p += CAB.size
        for lado, m in ((0, compra), (1, venda)):
            livro = antes[a][lado]
            while m:
                k = (m & -m).bit_length() - 1
                livro[k] = NIVEL.unpack_from(dados, p)
                p += NIVEL.size
                m &= m - 1
        yield a, ns, [[(round(x * passo[a], 3), q, c) for x, q, c in livro if x or q] for livro in antes[a]]


def guardar(t: pa.Table, nome: str, ns: int, destino: Path, compressao: str = "snappy") -> None:
    """<destino>\\<dia>\\<nome>_HHMMSS_uuuuuu.parquet, pela hora em que chegou a primeira linha; so' toma o nome depois de conferido."""
    quando = datetime.fromtimestamp(ns // 1_000_000_000, BRASILIA)
    pasta = destino / f"{quando:%Y-%m-%d}"
    pasta.mkdir(parents=True, exist_ok=True)
    arq = pasta / f"{nome}_{quando:%H%M%S}_{ns // 1000 % 1_000_000:06d}.parquet"
    tmp = arq.with_suffix(".tmp")
    pq.write_table(t, tmp, compression=compressao)
    if pq.ParquetFile(tmp).metadata.num_rows != len(t):
        raise RuntimeError(f"{tmp}: o parquet nao tem as {len(t)} linhas")
    tmp.replace(arq)


def gravar(linhas: list, tickers: list[str], destino: Path) -> None:
    col = {"ticker": [tickers[a] for a, _, _ in linhas], "ts_local_ns": [t for _, t, _ in linhas]}
    for i, lado in enumerate(("bid", "ask")):
        for j, c in enumerate(("price", "qtd", "count")):
            col[f"{lado}_{c}"] = [[x[j] for x in lados[i]] for _, _, lados in linhas]
    guardar(pa.table(col, schema=ESQUEMA), "bookdepth", linhas[0][1], destino, "zstd")


def horas_escritas(ms: np.ndarray) -> pa.Array:
    """"DD/MM/AAAA HH:MM:SS.mmm" como a DLL escreve; "" na que nao veio."""
    unicas, qual = np.unique(ms, return_inverse=True)
    iso = np.datetime_as_string(np.where(unicas == SEM_HORA, 0, unicas).astype("datetime64[ms]"), unit="ms").astype("U23")
    letra = iso.view("U1").reshape(len(iso), 23)[:, [8, 9, 4, 5, 6, 4, 0, 1, 2, 3, 10, *range(11, 23)]]
    letra[:, [2, 5]], letra[:, 10] = "/", " "
    textos = letra.copy().view("U23").ravel()
    textos[unicas == SEM_HORA] = ""
    return pa.array(textos).take(pa.array(qual))


def ofertas(arq: Path, tickers: list[str], destino: Path) -> int:
    n = 0
    with open(arq, "rb") as f:
        f.seek(len(OFERTAS))
        while len(v := np.fromfile(f, OFERTA, LINHAS_OFERTAS)):              # o registro cortado no fim fica de fora
            def nomes(x):
                if len(x) and x["casa"].max() >= len(tickers):
                    raise ValueError("tem um contrato que o nome do arquivo nao diz")
                return pa.array(np.array(tickers)[x["casa"]])
            for x in v[v["acao"] == PERDIDAS]:
                print(f"{arq.name}: *** {x['numero']} avisos nao couberam na fila antes das "
                      f"{datetime.fromtimestamp(int(x['chegou']) // 1_000_000_000, BRASILIA):%H:%M:%S}: faltam no offerbook ***")
            t = v[v["acao"] == TEORICO]
            if len(t):
                guardar(pa.table({"ticker": nomes(t), "preco": t["preco"], "qtd": t["numero"], "ts_local_ns": t["chegou"]}, schema=ESQUEMA_TEORICO),
                        "precoteorico", int(t["chegou"][0]), destino, "zstd")
            o = v[v["acao"] <= INTEIRO]
            if len(o):
                m, mudanca = o["marcas"], o["acao"] != INTEIRO
                col = {"ticker": nomes(o), "action": o["acao"].astype("i1"), "position": o["posicao"], "side": o["lado"].astype("i1"),
                       "qtd": o["qtd"].astype("i8"), "agent": o["corretora"], "offer_id": o["numero"], "price": o["preco"],
                       **{c: m & bit != 0 for c, bit in VEIO.items()}, "data_oferta": horas_escritas(o["hora"]), "ts_local_ns": o["chegou"],
                       "last_packet": pa.array(m & ULTIMA != 0, mask=mudanca), "first_packet": pa.array(m & PRIMEIRA != 0, mask=mudanca)}
                guardar(pa.table(col, schema=ESQUEMA_OFERTAS), "offerbook", int(o["chegou"][0]), destino)
            n += len(o) + len(t)
    return n


def converter(arq: Path, destino: Path) -> int:
    # "<AAAAMMDD>_<HHMMSS>_<WIN>_<WDO>_<BIT>[_<os que so' se gravam>].livro": os contratos do dia estao no nome, na ordem das casas
    tickers = arq.stem.split("_")[2:]
    with open(arq, "rb") as f:
        cabecalho = f.read(len(OFERTAS))
    if not cabecalho:
        return 0                                                             # o motor caiu antes de por alguma coisa nele
    if cabecalho == OFERTAS:
        return ofertas(arq, tickers, destino)
    bloco, n = [], 0
    for x in ler(arq.read_bytes(), tickers):
        bloco.append(x)
        if len(bloco) == LINHAS:
            gravar(bloco, tickers, destino)
            n, bloco = n + LINHAS, []
    if bloco:
        gravar(bloco, tickers, destino)
    return n + len(bloco)


def teste() -> None:
    import tempfile
    corpo = bytes.fromhex("0000e80300000000000003000000000000000100000000000000d08400000a0000000300cf840000070000000200"
                          "d18400000400000001000000b80b0000000000000200000000000000010000000000000000000000000000000000"
                          "d1840000050000000100"
                          "0300a00f00000000000001000000000000000000000000000000db380000840300000c00")
    tickers = ["WING27", "WDOF27", "BITF27", "DI1F29"]
    r = list(ler(CABECALHO + corpo + b"\x00\x00\x01", tickers))
    assert r == [(0, 1000, [[(170000.0, 10, 3), (169995.0, 7, 2)], [(170005.0, 4, 1)]]),
                 (0, 3000, [[(170000.0, 10, 3)], [(170005.0, 5, 1)]]),
                 (3, 4000, [[(14.555, 900, 12)], []])], r
    with tempfile.TemporaryDirectory() as d:
        a = Path(d) / f"20261228_085000_{'_'.join(tickers)}.livro"
        a.write_bytes(CABECALHO + corpo)
        assert converter(a, Path(d)) == 3
        t = pq.read_table(next(Path(d).glob("*/bookdepth_*.parquet")))
        assert t["ticker"].to_pylist() == ["WING27"] * 2 + ["DI1F29"] and t["bid_qtd"].to_pylist() == [[10, 7], [10], [900]]
        assert t["bid_price"].to_pylist()[2] == [14.555]
        # o arquivo de antes, so' com os tres do motor
        velho = Path(d) / "20261223_085000_WING27_WDOF27_BITF27.livro"
        velho.write_bytes(CABECALHO + corpo[:len(corpo) - 36])
        assert converter(velho, Path(d)) == 2
        # o que nasceu e nao chegou a receber nada (o motor caiu na hora): nada dele a guardar, e nao segura o dia
        nada = Path(d) / "20261223_090000_WING27_WDOF27_BITF27.livro"
        nada.write_bytes(b"")
        assert converter(nada, Path(d)) == 0
    teste_das_ofertas()
    print("ok")


def teste_das_ofertas() -> None:
    """Os mesmos registros da prova do motor (`o_registro_e_o_que_o_conversor_le`, em src/ofertas.rs)."""
    import tempfile
    corpo = bytes.fromhex("400e82650abaf11824a2127ea2010000017083d05d06000000000000007804410a000000720000002e01000000011f00"
                          "e095e5660abaf118003c97f39200000000000000000000000000000000000000d3fcffff00000000a700000002000f01"
                          "070000000000000024a2127ea20100006300000000000000000000008003b44004000000030000000000000004017f01"
                          "070000000000000000000000000000800000000000000000000000000004b44001000000000000000100000004017b01"
                          "08000000000000000000000000000000682801000000000000000000c864044100000000000000000000000064000000"
                          "090000000000000000000000000000000c00000000000000000000000000000000000000000000000000000065000000")
    with tempfile.TemporaryDirectory() as d:
        a = Path(d) / "20261216_085000_WING27_WDOF27_BITF27_ofertas.livro"
        a.write_bytes(OFERTAS + corpo + b"\x01" * 47)            # o ultimo, cortado no meio, nao conta
        assert converter(a, Path(d)) == 5, "quatro ofertas e um preco teorico"
        assert converter(a, Path(d)) == 5                        # a que se interrompeu se refaz por cima: nada em dobro
        arq, = Path(d).glob("*/offerbook_*.parquet")
        assert (arq.parent.name, arq.name) == ("2026-12-16", "offerbook_085800_113000.parquet"), arq
        t = pq.read_table(arq)
        assert t.schema.equals(ESQUEMA_OFERTAS), t.schema
        assert pq.ParquetFile(arq).metadata.row_group(0).column(0).compression == "SNAPPY", "a compressao"
        sim, nao = True, False
        assert [tuple(x.values()) for x in t.to_pylist()] == [
            ("WING27", 0, 302, 1, 10, 114, 7_000_000_000_001, 167_680.0, sim, sim, sim, sim, sim, "16/12/2026 08:58:00.100",
             1_797_422_280_113_000_000, None, None),
            ("WDOF27", 2, 167, 0, -813, 0, 0, 0.0, sim, sim, sim, sim, nao, "01/01/1990 00:00:00.000", 1_797_422_280_136_300_000, None, None),
            ("WDOF27", 4, 0, 1, 4, 3, 99, 5123.5, sim, sim, sim, sim, sim, "16/12/2026 08:58:00.100", 7, sim, sim),
            ("WDOF27", 4, 1, 1, 1, 0, 0, 5124.0, sim, sim, nao, sim, sim, "", 7, sim, sim)]
        arq = next(Path(d).glob("*/precoteorico_*.parquet"))
        assert pq.ParquetFile(arq).metadata.row_group(0).column(0).compression == "ZSTD", "a compressao"
        t = pq.read_table(arq)
        assert t.schema.equals(ESQUEMA_TEORICO) and t.to_pylist() == [{"ticker": "WING27", "preco": 167_065.0, "qtd": 75_880, "ts_local_ns": 8}]
        # as horas do comeco do calendario da DLL
        assert horas_escritas(np.array([SEM_HORA, -2_209_161_600_000, 1_797_411_480_100])).to_pylist() == [
            "", "30/12/1899 00:00:00.000", "16/12/2026 08:58:00.100"]
        # um contrato que o nome do arquivo nao tem: nada se grava com o nome errado
        ruim = Path(d) / "20261216_090000_WING27.livro"
        ruim.write_bytes(OFERTAS + corpo)
        try:
            converter(ruim, Path(d))
        except ValueError:
            pass
        else:
            raise AssertionError("a casa que o nome nao tem tinha de recusar")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("arquivos", nargs="*", type=Path)
    ap.add_argument("--destino", type=Path, default=Path(r"C:\rtrader\mercado"))
    ap.add_argument("--guardar", action="store_true", help="nao apaga o .livro")
    ap.add_argument("--teste", action="store_true")
    a = ap.parse_args()
    if a.teste:
        teste()
        return 0
    ruim = 0
    for arq in a.arquivos or sorted((AQUI / "dados" / "livros").glob("*.livro")):
        try:
            n = converter(arq, a.destino)
        except (OSError, ValueError, RuntimeError) as e:
            print(f"{arq.name}: {e}")
            ruim += 1
            continue
        if not a.guardar:
            arq.unlink()
        print(f"{arq.name}: {n} linhas")
    return 1 if ruim else 0


if __name__ == "__main__":
    sys.exit(main())
