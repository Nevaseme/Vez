// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::collections::VecDeque;

#[derive(Default)]
struct Fake {
    requests: Vec<String>,
    responses: VecDeque<Option<String>>,
}

impl Fetch for Fake {
    fn fetch(
        &mut self,
        service: Service,
        suffix: &str,
        deadline: Instant,
    ) -> Result<Option<Vec<u8>>> {
        assert!(deadline.saturating_duration_since(Instant::now()) <= Duration::from_secs(10));
        self.requests.push(format!("{}{suffix}", service as u8));
        Ok(self
            .responses
            .pop_front()
            .expect("unexpected request")
            .map(String::into_bytes))
    }
}

fn setup(bib: &str) -> Result<(tempfile::TempDir, PathBuf)> {
    let dir = tempfile::tempdir()?;
    let main = dir.path().join("main.typ");
    // Deliberately not valid UTF-8. Verification must not load these.
    fs::write(&main, [0xff, 0, 1])?;
    fs::write(dir.path().join("source.pdf"), [0xff, 0, 1])?;
    fs::write(dir.path().join("refs.bib"), bib)?;
    Ok((dir, main))
}

fn cross() -> Value {
    json!({"message":{"DOI":"10.1234/a","title":["A result"],"author":[{"family":"Smith"}],
        "issued":{"date-parts":[[2020,11]]},"update-to":[{"type":"retraction"}]}})
}

#[test]
fn identifiers_only_no_manuscript_or_attachments_and_offline_rechecks() -> Result<()> {
    let (dir, main) = setup(
        "@article{privatekey,doi={https://doi.org/10.1234/A},title={Private},author={Smith, Given},note={secret},file={source.pdf}}\n@article{second,doi={10.1234/a},title={A result}}",
    )?;
    let opts = Options {
        suggest: true,
        ..Default::default()
    };
    let mut fake = Fake::default();
    fake.responses.push_back(Some(cross().to_string()));
    let report = run(dir.path(), &main, &[], opts, &mut fake)?;
    assert_eq!(fake.requests, ["0/10.1234/a"]);
    assert_eq!(report["counts"]["mismatch"], 1);
    assert_eq!(report["counts"]["verified"], 1);
    let item = &report["entries"][0];
    assert_eq!(item["differences"][0]["field"], "title");
    assert_eq!(item["suggestions"][1]["to"], "2020");
    let cache = fs::read_to_string(cache_path(dir.path(), false)?)?;
    for s in [
        "privatekey",
        "Private",
        "Given",
        "secret",
        "source.pdf",
        "refs.bib",
    ] {
        assert!(!cache.contains(s))
    }
    fs::write(
        dir.path().join("refs.bib"),
        "@article{a,doi={10.1234/a},title={A result}}\n@article{c,pmid={123}}",
    )?;
    let offline = Options {
        offline: true,
        ..opts
    };
    let result = run(dir.path(), &main, &[], offline, &mut fake)?;
    assert_eq!(result["entries"][0]["cached"], true);
    assert_eq!(result["entries"][0]["status"], "verified");
    assert_eq!(result["entries"][1]["reason"], "cache_miss");
    assert_eq!(result["complete"], false);
    assert_eq!(fake.requests.len(), 1);
    Ok(())
}

#[test]
fn publication_retraction_and_missing_results_are_distinct() -> Result<()> {
    let (dir, main) = setup(
        "@article{a,doi={10.1234/a}}\n@article{b,pmid={123}}\n@article{c,arxiv={2310.01234}}\n@article{d,doi={10.1234/b}}\n@article{e,pmid={456}}",
    )?;
    let mut fake = Fake::default();
    fake.responses.extend([
        Some(cross().to_string()),
        Some(json!({"doi":"https://doi.org/10.1234/a","title":"A result","is_retracted":true}).to_string()),
        Some(json!({"result":{"uids":["123"],"123":{"uid":"123","title":"Work","pubtype":["Retracted Publication"]}}}).to_string()),
        Some(r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:a="http://arxiv.org/schemas/atom"><entry><id>http://arxiv.org/abs/2310.01234v1</id><title>Test &amp; code</title><a:doi>10.1234/final</a:doi></entry></feed>"#.into()),
        None,None,Some("unavailable".into())]);
    let report = run(
        dir.path(),
        &main,
        &[],
        Options {
            retractions: true,
            ..Default::default()
        },
        &mut fake,
    )?;
    let entries = &report["entries"];
    assert_eq!(entries[0]["status"], "retracted");
    assert_eq!(entries[1]["status"], "retracted");
    assert_eq!(entries[2]["status"], "preprint_published");
    assert_eq!(entries[2]["publishedDoi"], "10.1234/final");
    assert_eq!(entries[3]["status"], "not_found");
    assert_eq!(entries[4]["status"], "network_error");
    Ok(())
}

#[test]
fn citation_search_bounded_and_invalid_ids_do_not_leak_titles() -> Result<()> {
    let (dir, main) = setup(
        "@article{a,author={Smith, Given and Extra, Name},year=2020,title={A result!},note={private}}\n@article{b,author={Smith, Given},year=2020,title={Secret},doi={invalid}}",
    )?;
    let mut fake = Fake::default();
    fake.responses.push_back(Some(
        json!({"message":{"items":[cross()["message"]]}}).to_string(),
    ));
    let data = run(dir.path(), &main, &[], Default::default(), &mut fake)?;
    assert_eq!(
        fake.requests,
        ["0?query.bibliographic=a%20result%202020&query.author=smith&rows=4"]
    );
    assert_eq!(data["entries"][0]["status"], "verified");
    assert_eq!(data["entries"][1]["reason"], "insufficient_metadata");
    Ok(())
}

#[test]
fn invalid_documents_and_wrong_identifiers_never_verify() -> Result<()> {
    let (dir, main) = setup("@article{a,doi={10.1234/b}}\n@article{b,arxiv={2301.12345}}")?;
    let mut fake = Fake::default();
    fake.responses.extend([
        Some(cross().to_string()),
        Some("<!DOCTYPE x><feed/>".into()),
    ]);
    let data = run(dir.path(), &main, &[], Default::default(), &mut fake)?;
    assert_eq!(data["counts"]["network_error"], 2);
    assert!(!dir.path().join(".vez").exists());
    fs::write(
        dir.path().join("second.yml"),
        "other:\n  type: Article\n  doi: 10.1234/z",
    )?;
    assert!(run(dir.path(), &main, &[], Default::default(), &mut fake).is_err());
    let selected = [dir.path().join("second.yml")];
    let options = Options {
        offline: true,
        ..Default::default()
    };
    let data = run(dir.path(), &main, &selected, options, &mut fake)?;
    assert_eq!(data["entries"][0]["key"], "other");
    assert!(!dir.path().join(".vez").exists());
    Ok(())
}

#[test]
fn mock_http_audits_all_six_outcomes_and_the_wire() -> Result<()> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    let server = TcpListener::bind(("127.0.0.1", 0))?;
    let mut client = http::Client::default();
    client.loopback = Some(server.local_addr()?.port());
    let (dir, main) = setup(
        r#"@article{secret1,doi={10.1234/a},note={Private},file={source.pdf}}
@article{secret2,pmid={124},title={Private}}
@article{secret3,arxiv={2101.00001}}
@article{secret4,pmid={125}}
@article{secret5,doi={10.1234/b}}
@article{secret6,pmid={126}}"#,
    )?;
    fs::write(&main, "ThisPrivateManuscript")?;
    fs::write(dir.path().join("source.pdf"), "ThisPrivateAttachment")?;
    let worker = std::thread::spawn(move || -> Result<Vec<String>> {
        server.set_nonblocking(true)?;
        let mut requests = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while requests.len() < 7 {
            ensure!(Instant::now() < deadline, "Mock timeout");
            let (mut socket, _) = match server.accept() {
                Ok(v) => v,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            socket.set_nonblocking(false)?;
            socket.set_read_timeout(Some(Duration::from_secs(3)))?;
            let mut headers = String::new();
            let mut input = BufReader::new(&socket);
            while !headers.ends_with("\r\n\r\n") {
                ensure!(
                    input.read_line(&mut headers)? > 0 && headers.len() < 8192,
                    "Invalid request"
                );
            }
            requests.push(headers);
            let (code,body)=match requests.len() {
                1=>(200,cross().to_string()),
                2=>(200,json!({"result":{"uids":["124"],"124":{"uid":"124","title":"Different"}}}).to_string()),
                3=>(200,r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:a="http://arxiv.org/schemas/atom"><entry><id>https://arxiv.org/abs/2101.00001v2</id><title>Article</title><a:doi>10.1234/published</a:doi></entry></feed>"#.to_string()),
                4=>(200,json!({"result":{"uids":["125"],"125":{"uid":"125","title":"Paper","pubtype":["Retracted Publication"]}}}).to_string()),
                5|6=>(404,String::new()),
                _=>(503,String::new())
            };
            write!(
                socket,
                "HTTP/1.1 {code} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )?;
        }
        Ok(requests)
    });
    let report = run(dir.path(), &main, &[], Default::default(), &mut client)?;
    let requests = worker.join().unwrap()?;
    for (request,route) in requests.iter().zip([
        "api.crossref.org/works/10.1234/a",
        "eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi?db=pubmed&retmode=json&id=124",
        "export.arxiv.org/api/query?id_list=2101.00001",
        "eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi?db=pubmed&retmode=json&id=125",
        "api.crossref.org/works/10.1234/b",
        "api.openalex.org/works/https://doi.org/10.1234/b?select=doi,title,publication_year,authorships,is_retracted",
        "eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi?db=pubmed&retmode=json&id=126"
    ]) {
        assert!(request.starts_with(&format!("GET /{route} HTTP/")), "{request}");
        for forbidden in ["secret","private","source.pdf","refs.bib","content-length","transfer-encoding","cookie:","authorization:"] {
            assert!(!request.to_lowercase().contains(forbidden));
        }
    }
    for (i, status) in [
        "verified",
        "mismatch",
        "preprint_published",
        "retracted",
        "not_found",
        "network_error",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(report["entries"][i]["status"], *status, "{report}");
    }
    Ok(())
}
