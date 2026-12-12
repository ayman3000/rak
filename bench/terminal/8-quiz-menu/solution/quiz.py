import json, sys, termios, tty


def read_key():
    fd = sys.stdin.fileno()
    old = termios.tcgetattr(fd)
    try:
        tty.setcbreak(fd)
        return sys.stdin.read(1)
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old)


def main():
    with open("questions.json") as f:
        questions = json.load(f)
    right = answered = 0
    for n, item in enumerate(questions, 1):
        print(f"\nQuestion {n}/{len(questions)}: {item['q']}")
        for i, option in enumerate(item["options"], 1):
            print(f"  {i}. {option}")
        print("Your answer (1-4, q to quit): ", end="", flush=True)
        while True:
            key = read_key()
            if key == "q":
                print(f"\nScore: {right}/{answered}")
                return 0
            if key.isdigit() and 1 <= int(key) <= len(item["options"]):
                break
        print(key)
        answered += 1
        if int(key) - 1 == item["answer"]:
            right += 1
            print("Right")
        else:
            print(f"Wrong: {item['options'][item['answer']]}")
    print(f"\nScore: {right}/{len(questions)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
